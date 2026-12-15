# Refactor a GitFS module

Review $ARGUMENTS and its callers. Capture the behavior in Rust tests before simplifying it. Preserve raw filename bytes, handle lifetimes, write batching, and checkout recovery. Keep native callbacks small and avoid holding the filesystem lock across network calls. Run the checks in CONTRIBUTING.md.
