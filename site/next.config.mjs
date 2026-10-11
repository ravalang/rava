// The site is exported as static HTML (Design 134, decision 5); the Rust server in server/ serves it.
const config = {
  output: 'export',
  trailingSlash: true,
  images: { unoptimized: true },
  reactStrictMode: true,
  poweredByHeader: false,
};
export default config;
