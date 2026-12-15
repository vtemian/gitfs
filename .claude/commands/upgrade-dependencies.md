# Update Cargo dependencies

Inspect $ARGUMENTS with cargo tree. Check upstream release notes for changes to supported Rust versions and native library compatibility. Keep Cargo.toml and Cargo.lock consistent. Review the resolved dependency changes, run cargo audit if installed, and run the checks in CONTRIBUTING.md. Check the ABI on Linux x86_64, Linux ARM64, macOS x86_64 and macOS ARM64.
