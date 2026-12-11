# `just ci` is the portable gate: what the Windows CI job runs, and what
# anyone without the extra linters installed can run. `just ci-full` adds the
# Lua, spell and workflow checks the Ubuntu CI job runs.
#
# The Rust toolchain is pinned by `rust-toolchain.toml`. The Ubuntu job gets
# `just`, `typos` and `zizmor` from the pinned `taiki-e/install-action` commit;
# the Windows job installs a pinned, checksum-verified `just`. stylua,
# actionlint and Neovim are pinned by the version variables in
# `.github/workflows/ci.yml`.

# The portable gate: Rust format, check, lint and tests.
ci: fmt check lint test

# The full gate: `ci` plus the Lua, spelling and workflow checks.
ci-full: ci lua spell workflows

# Check Rust formatting.
fmt:
    cargo fmt --check

# Check the crate without producing binaries.
check:
    cargo check --locked

# Lint Rust, denying compiler warnings as well as the denied clippy groups.
lint:
    cargo clippy --all-targets --locked -- -D warnings

# Run the test suite.
test:
    cargo test --locked

# Check the embedded Neovim template's Lua formatting.
lua:
    stylua --check templates/nvim.lua

# Spell-check comments, strings and documentation.
spell:
    typos

# Check the GitHub Actions workflows for correctness and security.
workflows:
    actionlint
    zizmor .
