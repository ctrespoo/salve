# Salve setup preview

This standalone Windows design prototype simulates the setup flow for eight seconds. It opens no network connections, writes no application files and does not start Salve. The preview follows the Windows display language (Portuguese or English). Press Escape or use the close button to exit early.

From this directory, run `cargo run --locked --release --bin salve-setup-preview`. Use `cargo test --locked` to check both languages. To capture a frame, set `SALVE_PREVIEW_PNG` to a writable PNG path before running the tests.

To regenerate PNG and ICO assets from the brand SVGs, run `cargo run --locked --features resvg --bin icons`. This updates tracked files in the design and web directories. The release workflow does not build or distribute the prototype.
