# Managed Mail transport probe

This is a development-only, non-published sample, isolated from the production workspace and lockfile. It uses the exact router checkout supplied at `../router` (see the pinned CI workflow), the public managed-app SDK, and the existing mail-domain, mail-proto and mail-sam codecs.

The signed Secured app receives only SAM authority. A single owner drives the inherited app-channel and bounds event and line buffers, with no guest sockets, worker threads, direct networking or fallback. For each of POP3 (port 110) and SMTP (port 25), two transient Destinations and four logical streams exercise the canonical private STREAM path. POP3 uses synthetic authentication and UIDL parsing; SMTP checks multiline replies and a synthetic envelope, then RSET and QUIT without DATA. It does not contact Postman, send mail, handle real credentials or store mail. Only a bounded dev test transcript records phase and success markers.

The SAM 3.3 PRIMARY/STREAM fixture setup is explicit; the existing SAM codec parses the replies, validates the local destination and constructs the naming query. This does not claim the existing SAM 3.1 client state machine supports 3.3.

This is not a production implementation of the synchronous `MailTransport` API. The inherited-pipe sample has a serial event pump and relies on the trusted qualification harness's bounded lifetime, not a cancellable synchronous read guarantee. ADR-0002's worker-per-stream bridge does not fit the Secured no-thread profile. M006 still requires an explicit execution-model decision and safe cancellation/deadline semantics for the full mail runtime, plus storage qualification and user-owned live I2P tests. No sandbox expansion is needed or proposed for this proof.

CI builds the sample as a static Linux binary, checks absence of PT_INTERP, patches only the pinned router's disposable test harness, and runs the actual signed Secured package through canonical apphost/appd. The pinned router source is neither copied into the project nor added as a production dependency.
