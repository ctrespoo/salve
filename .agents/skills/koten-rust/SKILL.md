---
name: koten-rust
description: Use when writing, refactoring or reviewing Rust.
---

# Rust at Koten Jogos

- **Ownership and `.clone()`.** Prefer `&T`, `&str` and `&[T]` for read access. Pass small `Copy` types by value. Move values the owner no longer needs. Before cloning to satisfy the compiler, try shortening the borrow. Cloning a `Vec<T>` clones every element. `Arc::clone` shares the data and increments the atomic reference count. Accept copies that are necessary or cheap and simplify the code.
- **Frames and ticks.** Reuse buffers. Avoid deep copies, repeated allocations and intermediate `.collect()` calls. Filter before `.cloned()`. Compare the same scenario in an optimized build before and after the change.
- **States.** Model mutually exclusive states with an `enum`. In game rules, handle every variant in an exhaustive `match`. Group cases with `|` or a guard. Use `_` only when future variants should receive the same treatment. For external `#[non_exhaustive]` enums, explicitly handle known variants and provide a safe fallback for future ones.
- **Errors.** Use `Option` for expected absence and `Result` with `?` for recoverable failures. Reuse existing errors when they suffice. Prefer `thiserror` for typed engine and library errors, and `anyhow` to add context in executables and tools. Preserve the cause and identify the affected resource.
- **Input and Luau.** Convert data from the network, files and scripts into validated types at the boundary. Avoid `unwrap()` and `expect()` on external failures. Validate IDs before accessing resources, including after reloads. Provide batch operations. If a reload fails, keep the working version.
- **Concurrency.** Prefer a single owner for each mutable state. Consider channels for communication. `Arc` alone does not synchronize mutations. Release locks before calling scripts or suspending at `.await`.
- **APIs.** Limit `pub`, use distinct types for IDs and document public contracts and errors with `///`. Introduce traits when needed. When choosing between generics and `dyn Trait`, weigh compile time, binary size and performance.
- **Safety.** Prefer safe Rust. Isolate `unsafe` in small, safe APIs when necessary. Explain every unsafe block or implementation with a `// SAFETY:` comment. Document caller obligations in a `# Safety` section for public unsafe functions.
- **Verification.** Use `rustfmt`, `cargo check`, Clippy and tests focused on the change. Test behavior, including failures such as an invalid reload. Review `redundant_clone`, `needless_collect` and `large_enum_variant`. Justify local exceptions with `#[expect(...)]`. For content-only changes, check the scenario without invoking Cargo.
