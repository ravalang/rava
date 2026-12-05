# Complete service workflows

Rava composes audio, transcription, structured summarization, documents, persistence, and delivery with each stage retaining its own typed outcome.

A recording-to-delivery workflow begins with explicit capabilities for its input, output, providers, and delivery channel. The program reads and validates the recording, transcribes it, summarizes the transcript, prepares the document, saves the rendered result, and only then submits the message.

Each operation is handled before the next stage begins. That keeps authority, partial results, and external commitment visible in the program rather than hiding them behind an implicit workflow engine.

## Preserving useful results

`MeetingAnalysis` contains the transcript and summary. `PreparedMeeting` adds the checked email document and rendered HTML. `SavedMeeting` adds the write receipt, and `DeliveredMeeting` adds the delivery report.

A failure variant retains the completed value at the boundary where progress stops. An application can inspect or persist that value, correct its configuration, or choose an explicit retry.

A failed save prevents mail submission. A failed send retains the saved report, its receipt, the prepared document, and the completed analysis. A partial transcript or summary follows the service's typed outcome contract and stops the subsequent stage. Partial recipient acceptance retains recipient-specific observations in the delivery report.

## Cancellation and commitment

Grant revocation and cancellation follow the contracts of the operation that is active at that moment. Work completed before cancellation remains available. An external operation that may already have been accepted by another system reports its commitment state explicitly so the program can decide whether retrying is appropriate.

## Composing the stages

The workflow uses ordinary Rava values and calls. There is no separate workflow language. Typed outcomes, capabilities, document values, file receipts, and provider reports compose through the same function and control-flow model used elsewhere in Rava.
