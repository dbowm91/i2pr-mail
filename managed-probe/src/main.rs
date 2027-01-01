#![forbid(unsafe_code)]

use i2pr_app_proto::{AppId, AppService, Capability, HostToAppMessage};
use i2pr_app_sdk::{AppEvent, Session};
use std::io::Write;
use std::path::{Path, PathBuf};

#[path = "../fixtures/runtime_wire.rs"]
mod runtime_fixture;

struct BlockingStdin(std::io::Stdin);

impl tokio::io::AsyncRead for BlockingStdin {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        buffer: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::io::Read;
        let target = buffer.initialize_unfilled();
        match self.0.read(target) {
            Ok(read) => {
                buffer.advance(read);
                std::task::Poll::Ready(Ok(()))
            }
            Err(error) => std::task::Poll::Ready(Err(error)),
        }
    }
}

struct BlockingStdout(std::io::Stdout);

impl tokio::io::AsyncWrite for BlockingStdout {
    fn poll_write(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
        bytes: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        use std::io::Write;
        std::task::Poll::Ready(self.0.write(bytes))
    }

    fn poll_flush(
        mut self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::io::Write;
        std::task::Poll::Ready(self.0.flush())
    }

    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

fn note(path: &Path, step: &str, detail: serde_json::Value) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(
        file,
        "{}",
        serde_json::json!({ "step": step, "detail": detail })
    )
}

type ProbeSession = Session<BlockingStdin, BlockingStdout>;
type ProbeError = Box<dyn std::error::Error>;
use i2pr_mail_domain::MailService;
use i2pr_mail_proto::{pop3, smtp};
use i2pr_mail_sam::reply::{SamReplyKind, SamResult, expect_naming_value, parse_reply};

#[derive(Default)]
struct Lines {
    pending: std::collections::BTreeMap<u32, Vec<u8>>,
    retired: std::collections::BTreeSet<u32>,
}

impl Lines {
    async fn open(&mut self, session: &mut ProbeSession) -> Result<u32, ProbeError> {
        if self.pending.len() >= 4 || self.retired.len() >= 20 {
            return Err("stream limit".into());
        }
        let id = session.open(AppService::Sam).await?;
        if self.pending.insert(id, Vec::new()).is_some() || self.retired.contains(&id) {
            return Err("duplicate stream".into());
        }
        session.send(id, b"HELLO VERSION MIN=3.3 MAX=3.3\n").await?;
        let hello = self.sam_line(session, id, SamReplyKind::HelloReply).await?;
        if hello.option("VERSION") != Some("3.3") {
            return Err("unexpected SAM version".into());
        }
        Ok(id)
    }

    async fn line(&mut self, session: &mut ProbeSession, id: u32) -> Result<Vec<u8>, ProbeError> {
        for _ in 0..128 {
            let pending = self.pending.get_mut(&id).ok_or("unknown stream")?;
            if let Some(end) = pending.iter().position(|byte| *byte == b'\n') {
                return Ok(pending.drain(..=end).collect());
            }
            match session.next_event().await? {
                AppEvent::Data(frame) => {
                    let buf = self
                        .pending
                        .get_mut(&frame.stream_id)
                        .ok_or("unowned data")?;
                    if buf.len().saturating_add(frame.payload.len()) > 8192 {
                        return Err("read-ahead limit".into());
                    }
                    buf.extend_from_slice(&frame.payload);
                }
                AppEvent::Control(
                    HostToAppMessage::StreamClosed { stream_id }
                    | HostToAppMessage::StreamReset { stream_id, .. },
                ) => {
                    if !self.retired.contains(&stream_id) {
                        return Err("active stream terminated".into());
                    }
                }
                AppEvent::Control(HostToAppMessage::Health { .. }) => {}
                AppEvent::Control(_) => return Err("unexpected control event".into()),
            }
        }
        Err("event ceiling".into())
    }

    async fn sam_line(
        &mut self,
        session: &mut ProbeSession,
        id: u32,
        kind: SamReplyKind,
    ) -> Result<i2pr_mail_sam::reply::SamReply, ProbeError> {
        let bytes = self.line(session, id).await?;
        let reply = parse_reply(&bytes).map_err(|_| "invalid SAM reply")?;
        if reply.kind() != kind || reply.result() != SamResult::Ok {
            return Err("SAM reply refused".into());
        }
        Ok(reply)
    }

    async fn close(&mut self, session: &mut ProbeSession, id: u32) -> Result<(), ProbeError> {
        if !self.pending.get(&id).is_some_and(Vec::is_empty) {
            return Err("unconsumed data at close".into());
        }
        session.close_stream(id).await?;
        self.pending.remove(&id);
        self.retired.insert(id);
        Ok(())
    }

    async fn exchange(
        &mut self,
        session: &mut ProbeSession,
        from: u32,
        to: u32,
        wire: &[u8],
    ) -> Result<(), ProbeError> {
        session.send(from, wire).await?;
        if self.line(session, to).await? != wire {
            return Err("wire mismatch".into());
        }
        Ok(())
    }

    async fn pop_status(
        &mut self,
        session: &mut ProbeSession,
        from: u32,
        to: u32,
        wire: &[u8],
    ) -> Result<(), ProbeError> {
        session.send(from, wire).await?;
        let line = self.line(session, to).await?;
        if line != wire
            || !matches!(
                pop3::parse_status(&line),
                Ok(pop3::Pop3Reply::Status { positive: true, .. })
            )
        {
            return Err("invalid POP3 status".into());
        }
        Ok(())
    }

    async fn smtp_status(
        &mut self,
        session: &mut ProbeSession,
        from: u32,
        to: u32,
        wire: &[&[u8]],
        expected: u16,
    ) -> Result<(), ProbeError> {
        if wire.is_empty() || wire.len() > 8 {
            return Err("SMTP fixture response count".into());
        }
        for line in wire {
            session.send(from, line).await?;
        }
        let mut lines = Vec::new();
        for expected_line in wire {
            let line = self.line(session, to).await?;
            if line.as_slice() != *expected_line {
                return Err("SMTP wire mismatch".into());
            }
            lines.push(line);
        }
        let borrowed: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
        let reply = smtp::parse_reply(&borrowed).map_err(|_| "invalid SMTP reply")?;
        if reply.code != expected {
            return Err("SMTP code mismatch".into());
        }
        Ok(())
    }
}

async fn open_pair(
    session: &mut ProbeSession,
    lines: &mut Lines,
    name: &str,
    port: u16,
    phase: impl Fn(&str) -> std::io::Result<()>,
) -> Result<[u32; 4], ProbeError> {
    phase("peer")?;
    let peer = lines.open(session).await?;
    session
        .send(
            peer,
            format!("SESSION CREATE STYLE=PRIMARY ID={name}-peer DESTINATION=TRANSIENT\n")
                .as_bytes(),
        )
        .await?;
    lines
        .sam_line(session, peer, SamReplyKind::SessionStatus)
        .await?;
    session
        .send(
            peer,
            format!("SESSION ADD STYLE=STREAM ID={name}-listener FROM_PORT={port}\n").as_bytes(),
        )
        .await?;
    lines
        .sam_line(session, peer, SamReplyKind::SessionStatus)
        .await?;
    let lookup =
        i2pr_mail_sam::client::naming_lookup_command("ME").map_err(|_| "invalid lookup")?;
    session.send(peer, &lookup).await?;
    let naming = lines
        .sam_line(session, peer, SamReplyKind::NamingReply)
        .await?;
    let destination = expect_naming_value(&naming).map_err(|_| "missing fixture destination")?;
    i2pr_mail_sam::client::validate_destination(destination)
        .map_err(|_| "invalid fixture destination")?;

    phase("client")?;
    let client = lines.open(session).await?;
    session
        .send(
            client,
            format!("SESSION CREATE STYLE=PRIMARY ID={name}-client DESTINATION=TRANSIENT\n")
                .as_bytes(),
        )
        .await?;
    lines
        .sam_line(session, client, SamReplyKind::SessionStatus)
        .await?;
    session
        .send(
            client,
            format!("SESSION ADD STYLE=STREAM ID={name}-origin FROM_PORT=31000\n").as_bytes(),
        )
        .await?;
    lines
        .sam_line(session, client, SamReplyKind::SessionStatus)
        .await?;
    let accept = lines.open(session).await?;
    session
        .send(
            accept,
            format!("STREAM ACCEPT ID={name}-listener\n").as_bytes(),
        )
        .await?;
    let connect = lines.open(session).await?;
    session
        .send(
            connect,
            format!("STREAM CONNECT ID={name}-origin DESTINATION={destination} TO_PORT={port}\n")
                .as_bytes(),
        )
        .await?;
    lines
        .sam_line(session, connect, SamReplyKind::StreamStatus)
        .await?;
    lines
        .sam_line(session, accept, SamReplyKind::StreamStatus)
        .await?;
    let remote = lines.line(session, accept).await?;
    if !remote.starts_with(b"DESTINATION=") {
        return Err("missing accepted peer".into());
    }

    Ok([peer, client, accept, connect])
}

async fn runtime_wire(
    session: &mut ProbeSession,
    lines: &mut Lines,
    case: &runtime_fixture::WireCase,
    transcript: &Path,
) -> Result<(), ProbeError> {
    let [peer, client, accept, connect] =
        open_pair(session, lines, case.name, case.port, |_| Ok(())).await?;
    lines
        .exchange(session, accept, connect, case.greeting)
        .await?;
    for step in case.steps {
        lines
            .exchange(session, connect, accept, step.command)
            .await?;
        for reply in step.replies {
            lines.exchange(session, accept, connect, reply).await?;
        }
    }
    for id in [connect, accept, client, peer] {
        lines.close(session, id).await?;
    }
    note(
        transcript,
        "runtime-wire",
        serde_json::json!({
            "case": case.name, "port": case.port, "commands": case.steps.len(),
            "closed": 4, "verified": true,
        }),
    )?;
    Ok(())
}

async fn service_wire(
    session: &mut ProbeSession,
    lines: &mut Lines,
    service: MailService,
    transcript: &Path,
) -> Result<(), ProbeError> {
    let (name, port) = match service {
        MailService::Pop3 => ("pop", 110),
        MailService::Smtp => ("smtp", 25),
    };
    let phase = |step: &str| {
        note(
            transcript,
            "mail-phase",
            serde_json::json!({"service":name, "phase":step}),
        )
    };
    let [peer, client, accept, connect] = open_pair(session, lines, name, port, &phase).await?;
    phase("wire")?;
    match service {
        MailService::Pop3 => {
            lines
                .pop_status(session, accept, connect, b"+OK fixture ready\r\n")
                .await?;
            let user = pop3::user_command("fixture").map_err(|_| "invalid fixture user")?;
            lines.exchange(session, connect, accept, &user).await?;
            lines
                .pop_status(session, accept, connect, b"+OK user\r\n")
                .await?;
            let pass =
                pop3::pass_command("synthetic-not-secret").map_err(|_| "invalid fixture pass")?;
            lines.exchange(session, connect, accept, &pass).await?;
            lines
                .pop_status(session, accept, connect, b"+OK auth\r\n")
                .await?;
            lines
                .exchange(session, connect, accept, b"UIDL\r\n")
                .await?;
            lines
                .pop_status(session, accept, connect, b"+OK listing\r\n")
                .await?;
            let mut listing = Vec::new();
            for wire in [
                b"1 fixture-one\r\n".as_slice(),
                b"2 fixture-two\r\n",
                b".\r\n",
            ] {
                session.send(accept, wire).await?;
            }
            for _ in 0..3 {
                listing.push(lines.line(session, connect).await?);
            }
            let parsed =
                pop3::parse_uidl_listing(&listing).map_err(|_| "invalid fixture listing")?;
            if parsed.len() != 2
                || parsed[0].ordinal != 1
                || parsed[0].uidl != "fixture-one"
                || parsed[1].ordinal != 2
                || parsed[1].uidl != "fixture-two"
            {
                return Err("POP3 listing mismatch".into());
            }
            lines
                .exchange(session, connect, accept, b"QUIT\r\n")
                .await?;
            lines
                .pop_status(session, accept, connect, b"+OK bye\r\n")
                .await?;
        }
        MailService::Smtp => {
            lines
                .smtp_status(session, accept, connect, &[b"220 fixture ready\r\n"], 220)
                .await?;
            lines
                .exchange(session, connect, accept, b"EHLO fixture.invalid\r\n")
                .await?;
            lines
                .smtp_status(
                    session,
                    accept,
                    connect,
                    &[b"250-fixture\r\n", b"250 SIZE 42\r\n"],
                    250,
                )
                .await?;
            let from = smtp::mail_from_command("sender@fixture.invalid")
                .map_err(|_| "invalid fixture envelope")?;
            let to = smtp::rcpt_to_command("recipient@fixture.invalid")
                .map_err(|_| "invalid fixture envelope")?;
            lines.exchange(session, connect, accept, &from).await?;
            lines
                .smtp_status(session, accept, connect, &[b"250 sender ok\r\n"], 250)
                .await?;
            lines.exchange(session, connect, accept, &to).await?;
            lines
                .smtp_status(session, accept, connect, &[b"250 recipient ok\r\n"], 250)
                .await?;
            // No DATA: the synthetic transaction is discarded.
            lines
                .exchange(session, connect, accept, b"RSET\r\n")
                .await?;
            lines
                .smtp_status(session, accept, connect, &[b"250 reset\r\n"], 250)
                .await?;
            lines
                .exchange(session, connect, accept, b"QUIT\r\n")
                .await?;
            lines
                .smtp_status(session, accept, connect, &[b"221 bye\r\n"], 221)
                .await?;
        }
    }
    phase("close")?;
    for id in [connect, accept, client, peer] {
        lines.close(session, id).await?;
    }
    note(
        transcript,
        "mail-wire",
        serde_json::json!({"service":name,"port":port,"closed":4,"verified":true}),
    )?;
    Ok(())
}

fn run() -> Result<(), ProbeError> {
    let mut app = None;
    let mut instance = None;
    for arg in std::env::args().skip(1) {
        if let Some(value) = arg.strip_prefix("--i2pr-app-id=") {
            if app.replace(AppId::parse(value.to_owned())?).is_some() {
                return Err("duplicate app identity".into());
            }
        } else if let Some(value) = arg.strip_prefix("--i2pr-app-instance=") {
            if instance.replace(value.parse::<u128>()?).is_some() {
                return Err("duplicate instance".into());
            }
        } else {
            return Err("unknown argument".into());
        }
    }
    let app = app.ok_or("missing app identity")?;
    if app.as_str() != "catalog.mail.samwire" {
        return Err("unexpected fixture identity".into());
    }
    let instance = instance.filter(|id| *id != 0).ok_or("missing instance")?;
    let data =
        PathBuf::from(std::env::var_os("I2PR_APP_DATA_DIR").ok_or("missing app data directory")?);
    let transcript = data.join(format!("transcript-{}-{instance}.jsonl", app.as_str()));
    note(
        &transcript,
        "start",
        serde_json::json!({"instance": instance.to_string()}),
    )?;
    let result: Result<(), ProbeError> = futures_executor::block_on(async {
        let mut session = Session::connect(
            BlockingStdin(std::io::stdin()),
            BlockingStdout(std::io::stdout()),
            app,
            instance.to_string(),
        )
        .await?;
        if session.capabilities().collect::<Vec<_>>() != [Capability::Sam] {
            return Err("unexpected grant set".into());
        }
        note(&transcript, "capabilities", serde_json::json!(["Sam"]))?;
        let mut lines = Lines::default();
        service_wire(&mut session, &mut lines, MailService::Pop3, &transcript).await?;
        service_wire(&mut session, &mut lines, MailService::Smtp, &transcript).await?;
        for case in runtime_fixture::CASES {
            runtime_wire(&mut session, &mut lines, case, &transcript).await?;
        }
        note(&transcript, "complete", serde_json::json!({}))?;
        Ok(())
    });
    if result.is_err() {
        note(
            &transcript,
            "fixture-error",
            serde_json::json!("managed mail wire failed"),
        )?;
    }
    result
}
fn main() -> std::process::ExitCode {
    if run().is_ok() {
        std::process::ExitCode::SUCCESS
    } else {
        eprintln!("managed mail wire qualification failed");
        std::process::ExitCode::FAILURE
    }
}
