# HTTP/1 server framing policy

Rava Design 159 rejects Content-Length together with Transfer-Encoding, in either
field order, before application admission. It accepts one transfer coding, chunked;
repeated Transfer-Encoding and other transfer codings are refused. Hyper upstream
allows the RFC 9112 alternative of processing Transfer-Encoding and closing the
connection. This patch selects Rava's stricter server policy. Client parsing is unchanged.

Changed file: src/proto/h1/role.rs. Raw-wire host tests exercise both field orders,
repeated encodings, malformed framing and valid chunked requests.
