//! Real protocol and store witness for the shared managed SAM wire script.
use crate::{
    ByteStream, MailTransport, OperationControl, SmtpSubmission, SubmitError, TransportError,
    submit_smtp, sync_pop3,
};
use i2pr_mail_domain::{
    MailService, ReceiveState, StoredMessageState, SubmissionProgress, SubmissionState,
};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[path = "../../../../managed-probe/fixtures/runtime_wire.rs"]
mod runtime_fixture;
use runtime_fixture::{CASES, WireCase};

struct Progress {
    case: &'static WireCase,
    opened: bool,
    step: usize,
    pending: Vec<u8>,
    replies: VecDeque<u8>,
}

struct ScriptTransport(Arc<Mutex<Progress>>);

impl ScriptTransport {
    fn new(case: &'static WireCase) -> Self {
        Self(Arc::new(Mutex::new(Progress {
            case,
            opened: false,
            step: 0,
            pending: Vec::new(),
            replies: VecDeque::from(case.greeting.to_vec()),
        })))
    }

    fn assert_finished(&self) {
        let progress = self.0.lock().unwrap();
        assert!(progress.opened);
        assert_eq!(
            progress.step,
            progress.case.steps.len(),
            "{}",
            progress.case.name
        );
        assert!(progress.pending.is_empty());
        assert!(progress.replies.is_empty());
    }
}

struct ScriptStream {
    progress: Arc<Mutex<Progress>>,
    control: OperationControl,
}

impl MailTransport for ScriptTransport {
    fn open(
        &self,
        service: MailService,
        control: OperationControl,
    ) -> Result<Box<dyn ByteStream>, TransportError> {
        control.check()?;
        let mut progress = self.0.lock().map_err(|_| TransportError::Io)?;
        let expected = match progress.case.port {
            110 => MailService::Pop3,
            25 => MailService::Smtp,
            _ => return Err(TransportError::Denied),
        };
        if progress.opened || service != expected {
            return Err(TransportError::Denied);
        }
        progress.opened = true;
        Ok(Box::new(ScriptStream {
            progress: self.0.clone(),
            control,
        }))
    }
}

impl ByteStream for ScriptStream {
    fn read(&mut self, output: &mut [u8]) -> Result<usize, TransportError> {
        self.control.check()?;
        let mut progress = self.progress.lock().map_err(|_| TransportError::Io)?;
        if output.is_empty() {
            return Ok(0);
        }
        let Some(byte) = progress.replies.pop_front() else {
            return Err(TransportError::Closed);
        };
        output[0] = byte;
        Ok(1)
    }

    fn write_all(&mut self, input: &[u8]) -> Result<(), TransportError> {
        self.control.check()?;
        let mut progress = self.progress.lock().map_err(|_| TransportError::Io)?;
        if !progress.replies.is_empty() {
            return Err(TransportError::Io);
        }
        let case = progress.case;
        let step = case
            .steps
            .get(progress.step)
            .ok_or(TransportError::Denied)?;
        if input.len() > step.command.len().saturating_sub(progress.pending.len()) {
            return Err(TransportError::Denied);
        }
        progress.pending.extend_from_slice(input);
        if !step.command.starts_with(&progress.pending) {
            return Err(TransportError::Denied);
        }
        if progress.pending.len() == step.command.len() {
            progress.pending.clear();
            for reply in step.replies {
                progress.replies.extend(reply.iter().copied());
            }
            progress.step += 1;
        }
        Ok(())
    }
}

#[test]
fn shared_managed_wire_runtime_reopens_uidl_state_and_keeps_refused_smtp_retry_safe() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = i2pr_mail_store::Store::open(directory.path()).unwrap();
    let initial = ScriptTransport::new(CASES[0]);
    let report = sync_pop3(
        &initial,
        &mut store,
        "fixture-account",
        "fixture",
        "fixture-pass",
    )
    .unwrap();
    initial.assert_finished();
    assert_eq!(
        (
            report.remote_count,
            report.headers_cached,
            report.bodies_cached
        ),
        (2, 1, 1)
    );
    let first = store
        .message_by_uidl("fixture-account", "fixture-one")
        .unwrap()
        .unwrap();
    let second = store
        .message_by_uidl("fixture-account", "fixture-two")
        .unwrap()
        .unwrap();
    assert_eq!(
        first.state,
        StoredMessageState::Receive(ReceiveState::HeaderCached)
    );
    assert_eq!(
        second.state,
        StoredMessageState::Receive(ReceiveState::BodyCached)
    );
    assert_eq!(
        store.raw_for_message(&first.id).unwrap().unwrap(),
        b"Subject: first\r\n\r\n"
    );
    assert_eq!(
        store.raw_for_message(&second.id).unwrap().unwrap(),
        b"Subject: second\r\n\r\nbody\r\n"
    );
    assert!(
        store
            .mark_delete_pending("fixture-account", "fixture-one")
            .unwrap()
    );
    drop(store);

    let mut store = i2pr_mail_store::Store::open(directory.path()).unwrap();
    assert_eq!(
        store
            .message_by_uidl("fixture-account", "fixture-one")
            .unwrap()
            .unwrap()
            .state,
        StoredMessageState::Receive(ReceiveState::DeletePending)
    );
    let reconnect = ScriptTransport::new(CASES[1]);
    let report = sync_pop3(
        &reconnect,
        &mut store,
        "fixture-account",
        "fixture",
        "fixture-pass",
    )
    .unwrap();
    reconnect.assert_finished();
    assert_eq!(
        (
            report.remote_count,
            report.headers_cached,
            report.bodies_cached
        ),
        (2, 0, 0)
    );
    drop(store);

    let mut store = i2pr_mail_store::Store::open(directory.path()).unwrap();
    let first_after = store
        .message_by_uidl("fixture-account", "fixture-one")
        .unwrap()
        .unwrap();
    let second_after = store
        .message_by_uidl("fixture-account", "fixture-two")
        .unwrap()
        .unwrap();
    assert_eq!(first_after.id, first.id);
    assert_eq!(
        first_after.state,
        StoredMessageState::Receive(ReceiveState::RemoteDeletionCommitted)
    );
    assert_eq!(second_after, second);
    assert_eq!(
        store.messages_for_account("fixture-account").unwrap().len(),
        2
    );
    assert_eq!(
        store.raw_for_message(&second.id).unwrap().unwrap(),
        b"Subject: second\r\n\r\nbody\r\n"
    );

    let smtp = ScriptTransport::new(CASES[2]);
    let recipients = vec![("recipient@fixture.invalid".to_owned(), "To".to_owned())];
    let raw = b"Subject: synthetic\r\n\r\nnot delivered\r\n";
    assert_eq!(
        submit_smtp(
            &smtp,
            &mut store,
            SmtpSubmission {
                account_id: "fixture-account",
                outbox_id: "refused-outbox",
                from: "sender@fixture.invalid",
                recipients: &recipients,
                username: "fixture",
                password: "fixture-pass",
                raw,
                control: OperationControl::new(Duration::from_secs(30)),
            },
        ),
        Err(SubmitError::RecipientRejected)
    );
    smtp.assert_finished();
    drop(store);

    let store = i2pr_mail_store::Store::open(directory.path()).unwrap();
    assert_eq!(
        store.outbox_state("refused-outbox").unwrap(),
        Some((
            SubmissionState::FailedSafeToRetry,
            SubmissionProgress::NotStarted
        ))
    );
    assert_eq!(store.outbox_raw("refused-outbox").unwrap().unwrap(), raw);
    assert_eq!(
        store.outbox_recipients("refused-outbox").unwrap(),
        recipients
    );
    assert!(store.sent_raw("sent-refused-outbox").unwrap().is_none());
}
