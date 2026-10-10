# Provider configuration examples

These manifests use the same `summarize.rava` and `transcribe.rava` programs. Select the provider by choosing a manifest. Replace its `YOUR_*_MODEL` identifier with the model selected for the account and configure the named credential reference in the local host. The model placeholders are syntactically valid so packages can be checked without a credential.

Text packages use `--grant using=text`. Speech packages use `--grant input=reader --grant using=speech` and read `examples/services/input/input.wav`. Static checking reads source and configuration only. Running a package contacts its configured provider.

xAI and Groq explicitly select `json-schema` or `json-object` output mode. Choose a model that supports the selected mode. DeepSeek uses `json-object` with the complete schema in the request instructions and local response validation. Anthropic and Gemini use their native schema fields. `reported_models` can list explicit accepted response model identities where a selected alias resolves to a different reported name.

Deepgram receives the original recording directly. AssemblyAI uploads it once, submits one transcription job and polls that job within the declared deadline. `SpeechIssue.Pending` retains the job receipt when a subsequent poll fails. Cancellation and timeout after submission also retain the acknowledged job identity.

Live qualification is a separate execution profile. Record selected models, granted endpoints, input identities, request counts and actual receipts. Supply test credentials locally and choose any mail test recipients explicitly when M06-03e is ready.
