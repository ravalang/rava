# Email examples

`inspect.rava` constructs and inspects a checked email locally. It requires no provider or credential. `report.rava` converts structured Text into HTML and a UTF-8 attachment, builds an EmailDocument, and submits it through the selected MailProvider. Its failure result retains that prepared document together with the mail issue.

The five manifests demonstrate implicit TLS, required STARTTLS, OAuth2, an explicitly unauthenticated TLS relay and the Resend API. They share the same Rava source. Static checking does not resolve credentials or contact a server:

```sh
./target/debug/rava run examples/mail/inspect.rava
./target/debug/rava check --manifest examples/mail/smtp-starttls.toml
./target/debug/rava check --manifest examples/mail/resend.toml
```

Before live execution, replace the example endpoint, username and sender with the account's configuration. Update the program's explicit recipient and the grant's allowed_recipients list together. Configure the named local environment variable or embedding credential resolver with the current password, app password or OAuth access token. Token acquisition and refresh belong to the account's credential workflow. The none-auth relay configuration does not read its unused credential reference.

The launch form is `rava run --manifest examples/mail/smtp-starttls.toml --grant using=mail`. It sends mail through that configured server. The development tests instead inject local test servers, fixture certificates and synthetic credentials; they never use the example account or a real recipient.

A successful report records submission acceptance. SMTP reports correlate the server acknowledgement with the submitted Message-ID; Resend reports carry its returned message ID. Recipient-server delivery observations come from a separate status/event integration. The [mail guide](../../docs/guides/MAIL.md) describes the value contracts, failure outcomes and keyed submission.
