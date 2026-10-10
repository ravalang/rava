# Design 33 — Checked email and configurable delivery

**Status:** Implemented in Rava 0.0.2. Designs 29–32 govern service values, authority and runtime integration. This design supplies the SMTP and Resend submission paths on both engines.

## Purpose and boundaries

Applications construct a checked email from structured Text, optional Html and explicit attachment bytes, then submit it to explicit recipients through MailProvider. The host supplies sender identity, endpoint and credentials. The resulting report records submission acceptance and recipient-specific outcomes. SMTP supports configured servers through verified implicit TLS or required STARTTLS. Resend supports its compiled HTTPS endpoint and optional keyed requests. Receiving mail, delivery webhooks, OAuth token acquisition/refresh and additional vendor APIs remain separate integrations; the credential resolver supplies the current password or access token at launch.

## Values and source operations

Recipient is an opaque checked mailbox. Its local part uses ASCII dot-atom syntax; international domains normalize through IDNA. Quoted local parts, address lists, display-name syntax and SMTPUTF8 local parts are outside this initial address profile. Domain matching is case-insensitive; local spelling is preserved. Duplicate recipients use exact normalized mailbox equality. Every recipient originates in a program value or explicit external input.

MailAttachment is opaque, retaining name:String, content:Bytes and type:String. Names allow Unicode but exclude path separators, controls, dot/dot-dot and empty values. MIME types use a checked ASCII type/subtype token. EmailDocument retains subject:String, body:Text, html:Option<Html>, attachments:List<MailAttachment>. Construction checks header boundaries and sizes and requires body content, HTML content or at least one attachment. Empty subjects are valid. Duplicate attachment names are rejected. Fields are readable through accessors, preserving the original Text and attachment bytes. DeliveryKey is a checked nonempty visible-ASCII string, up to the Resend protocol's 256-character bound.

```text
recipient(from: String) -> Outcome<Recipient,MailIssue>
recipient address(from: Recipient) -> String
mail attachment(name: String, content: Bytes, type: String) -> Outcome<MailAttachment,MailIssue>
make email(subject: String, body: Text, html: Option<Html>, attachments: List<MailAttachment>) -> Outcome<EmailDocument,MailIssue>
email subject(from: EmailDocument) -> String
email text(from: EmailDocument) -> Text
email html(from: EmailDocument) -> Option<Html>
email attachments(from: EmailDocument) -> List<MailAttachment>
delivery key(from: String) -> Outcome<DeliveryKey,MailIssue>
send message(to: List<Recipient>, content: EmailDocument, using: MailProvider) -> Outcome<DeliveryReport,MailIssue>
send keyed message(to: List<Recipient>, content: EmailDocument, key: DeliveryKey, using: MailProvider) -> Outcome<DeliveryReport,MailIssue>
```

Only the two sending operations carry Network effect. MailIssue appends UnsupportedFeature and IdempotencyConflict. The existing report, recipient, commitment and partial-result shapes remain intact. The new operations use native codes 106–116, in the order above.

## Configuration and authority

`resend-mail` version 1.0.0/schema 1 becomes executable. Its sender field retains the existing configuration shape. `smtp-mail` version 1.0.0/schema 1 requires sender, security, authentication, username and ehlo_name. Security is `tls` or `starttls`. Authentication is `plain`, `login`, `xoauth2`, `oauthbearer` or `none`; username must be empty only for none. The selected mechanism must be advertised by the server after TLS. Passwords and OAuth access tokens use the existing credential_env reference, snapshot, redaction and revocation lifecycle. Unauthenticated relays explicitly select none and avoid credential lookup.

An SMTP grant contains one endpoint: `smtps://HOST:PORT` for tls or `smtp://HOST:PORT` for starttls. The explicit port and scheme identify the authorized server; configuration must agree. Other adapters retain HTTPS-only origins. SMTP origins are normalized and credentials, paths, queries and fragments are rejected. SMTP grants permit only send. This extends Design 30's provider-origin grammar while preserving HTTPS restrictions on the existing adapters.

Both mail configurations optionally constrain allowed_recipients with an explicit list of normalized mailbox strings. An empty list denies every recipient; absence permits the program-supplied recipient list. The bound sender is the only envelope/header sender. The embedding host owns and attenuates these grants. Certificate trust, DNS resolution, private-address policy and concurrent-request admission reuse the existing host policy. Addresses are resolved once, checked as a set and connected directly; TLS validates the configured hostname. STARTTLS requires a successful upgrade followed by a new EHLO before authentication. Cleartext credential or message delivery is unavailable.

## Encoding and request lifecycle

The pure mail module constructs deterministic JSON for Resend and standards-based MIME for SMTP. Unicode subjects use folded RFC2047 encoded words; text and attachments use base64 MIME parts with CRLF and 76-character transfer lines. Unicode filenames use RFC2231 parameters. Multipart boundaries derive from the prepared message identity. The SMTP message includes host-generated Date and Message-ID; queued acceptance correlates with that Message-ID. Attachment bytes come from immutable Bytes, and no path or attachment URL is fetched during delivery.

SMTP performs one connection and one transaction: greeting, EHLO, optional STARTTLS and new EHLO, AUTH, MAIL FROM, one RCPT TO per supplied recipient, DATA, final reply, QUIT. Server reply codes and multiline framing are validated with bounded storage. Advertised SIZE is checked before MAIL. Recipients rejected at RCPT remain individually rejected; DATA is sent only when at least one recipient was accepted for the envelope. The report is perfect only when all requested recipients are accepted for submission. Mixed or entirely rejected recipient results return Incomplete with the complete recipient list and observed commitment. An accepted envelope recipient becomes an accepted submission only after the final DATA acknowledgement.

One monotonic deadline covers preparation, DNS, TLS, authentication, replies and message transfer. Cancellation/revocation interrupts the same operation. Before transmission of DATA's terminator, the message is NotSubmitted; while acceptance is uncertain it is Unknown. A final success reply establishes Acknowledged and is retained even when connection shutdown fails. Interrupted work preserves known rejected recipients and any acknowledgement in a partial report. Raw server diagnostic text, credentials and bodies stay outside routine error messages.

Resend posts one body to /emails. A valid success ID establishes acknowledgement; invalid or interrupted success responses retain Unknown commitment and recipient observations. Documented non-success responses map to typed credential, permission, rate, validation or idempotency outcomes. Keyed submission forwards the caller's stable DeliveryKey. The provider's 24-hour retention/conflict policy applies; Rava performs no automatic retry. SMTP returns UnsupportedFeature for keyed send before connecting because standard SMTP provides no equivalent duplicate-submission guarantee.

## Ownership, cost and testing

Checked values retain their original managed descendants across scopes, closures and tail transfer. Every operation validates the native/core shape and checked-value invariants. Result publication uses the collection transaction and reclaims intermediate allocations on failure. ServiceLimits supplies byte and temporary-memory allowances, with units bounding recipient/attachment counts. Grant limits narrow wire sizes; the host narrows operation scratch to available managed heap. Encoding and parsing are linear in message bytes and recipient count. MIME construction checks its allocation bound before creating the output; SMTP line and total-reply bounds constrain hostile servers. New dependencies are limited to already-pinned cached TLS/base64 packages.

Pure tests cover mailbox/IDNA normalization, header injection, empty and malformed documents, MIME round-trip content, exact attachment bytes, deterministic keyed JSON, duplicate handling, response IDs and size boundaries. Protocol tests use synthetic local TLS/STARTTLS servers for every authentication mechanism, certificate failure, stripped STARTTLS, changed EHLO capabilities, partial/all recipient rejection, oversized/malformed replies, failed authentication, disconnect around DATA, deadlines, cancellation, revocation and cleanup. Resend tests use local HTTPS with synthetic credentials and a controlled idempotency ledger. Source tests cover effects, opacity, result consumption, accessors, resource retention and native/reference agreement. Complete programs build and deliver a summary document and retain that prepared document on send failure. No live account or real recipient is used in development tests.

## Affected implementation

rava-services owns checked values, configuration, MIME/JSON and API normalization. rava-host owns credential snapshots, SMTP/HTTPS execution and commitment. rava-core/compiler add the opaque shapes, operation signatures and catalog availability. rava-runtime imports/exports checked values and results transactionally. Native and reference backends use the existing resource-operation dispatch. Examples, the normative library and the coverage registry record the profile and its tested scope.

## Protocol references

SMTP: https://www.rfc-editor.org/rfc/rfc5321.html
STARTTLS: https://www.rfc-editor.org/rfc/rfc3207.html
SMTP authentication: https://www.rfc-editor.org/rfc/rfc4954.html
MIME and encoded headers: https://www.rfc-editor.org/rfc/rfc2045.html ; https://www.rfc-editor.org/rfc/rfc2047.html ; https://www.rfc-editor.org/rfc/rfc2231.html
OAuth SASL: https://www.rfc-editor.org/rfc/rfc7628.html ; https://developers.google.com/workspace/gmail/imap/xoauth2-protocol
Resend: https://resend.com/docs/api-reference/emails/send-email ; https://resend.com/docs/dashboard/emails/idempotency-keys

Protocol details: SMTP AUTH initial command lines retain the standard 512-octet bound; larger credentials use a challenge response with the configured authentication-buffer allowance. XOAUTH2 failure continuations are empty; OAUTHBEARER uses the encoded single control-A response. Mailbox parsing admits up to 1,024 raw UTF-8 bytes before enforcing normalized protocol lengths. Filename continuations stream directly into the bounded MIME output.

Integration uses the shared provider-origin validator in both compiler manifests and host grants. Adapter binding subsequently enforces HTTPS for existing services and matching SMTP scheme/security for mail. SASL challenges are validated as base64; malformed challenges are cancelled. Unicode MIME headers and original attachment bytes are independently decoded by the Python email parser. The official Resend Node SDK attachment interface confirms optional contentType, serialized as content_type by its request mapping.

Resend conflict refinement: HTTP 409 responses are classified by their bounded machine-readable error name. invalid_idempotent_request maps to IdempotencyConflict; concurrent_idempotent_requests and resource_locked map to Unavailable. The latter are temporary conditions for the same caller-controlled request. A missing, malformed or unrecognized 409 name retains a partial report with Unknown commitment. This replaces the initial generic 409 mapping. No automatic retry is added. The reference is Resend's official error catalog, https://resend.com/docs/api-reference/errors.
