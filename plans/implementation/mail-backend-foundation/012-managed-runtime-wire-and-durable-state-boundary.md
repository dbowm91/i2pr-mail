# M012 — Managed runtime-wire and durable-state boundary

Status: active, native qualification pending.

M006 remains blocked. Main `59d8f02090168f185038ffff4ef35c06c5f51aa1` contains the signed
Secured SAM-only codec sample (merged #2) and local runtime/store
foundation. The old reachability blocker no longer describes the
private SAM path.

## Controlled qualification

A common development-only synthetic wire script is used in two
independent lanes:

- Existing signed canonical AppHost/appd Secured sample, pinned router
  `ae34a391f8826b0a69b72bfab2484c2bf130179e`, SAM-only grant and
  four connection ceiling unchanged. Preserve the existing POP UIDL and
  SMTP envelope/RSET codec cases. Add three private loopback exchanges:
  POP3 initial CAPA/auth/STAT/UIDL/LIST/TOP/RETR/QUIT, reordered UIDL
  reconnect with DELE 2/QUIT, SMTP AUTH LOGIN/envelope refusal before
  DATA. Validate every exact command and reply and close all twenty
  logical handles sequentially, with no guest socket or thread.
- Real host mail-runtime test, Rust 1.88 production workspace only.
  Consume the same exact script through the single authorized
  `MailTransport` seam, rejecting early/mismatching commands. Exercise
  actual POP3 sync, close/reopen the real store, reorder UIDL ordinal,
  verify cache identities and deletion commit without refetch. Exercise
  SMTP recipient refusal; reopen and verify the retained outbox and
  `FailedSafeToRetry/NotStarted`, no sent message.

These are compositional local witnesses, not a single signed in-guest
runtime test or a cross-process store restart. The shared script is
synthetic and carries no real mailbox credentials, mail or address.

## Remaining production blocker

The pinned AppHost's `sandbox.rs::syscall_allowlist` permits bounded
file operations such as open, read, write and fsync but excludes
`pwrite64` and `ftruncate`; unlisted syscalls kill the guest.
Current router main 866094d5 has the same relevant omission. Normal
SQLite file-backed writes use positional writes. This is a
source-level incompatibility, not an assertion that in-guest SQLite
was executed or a reason to change the sandbox. A reviewed cooperative
managed persistence design, such as a separate typed per-app storage
capability with quota and ownership, is a later architecture decision.
The sample's blocking inherited-pipe owner does not provide the
production `OperationControl` guarantee during a blocking read.
A cancellation-safe execution seam requires separate qualification.

## Gates

Canonical `scripts/verify.sh quick` on the exact root workspace; signed
static Secured sample on the exact pinned router (existing dev-only
manifest, no shipping Git dependency or lock changes). No public I2P
peers, actual mail, account credentials, additional capabilities,
sandbox relaxation or release. Closure requires both hosted results.
