#![forbid(unsafe_code)]
fn main() {
    let status = rava_lsp::serve(std::io::BufReader::new(std::io::stdin()), std::io::stdout())
        .unwrap_or_else(|error| {
            rava_lsp::transport::report(&error);
            1
        });
    std::process::exit(status);
}
