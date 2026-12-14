# Contributing to lightfield-client

Thanks for helping improve this independent Rust client. [Lexi Viripaeff](https://github.com/lexsf)
maintains it. The [code of conduct](CODE_OF_CONDUCT.md) applies in issues, pull
requests and reviews.

## Where to start

- **Found a bug?** Search the [issue tracker](https://github.com/lexsf/lightfield-client/issues)
  first. Include the commit, the smallest example you can share, and the result
  you expected. A failing test with invented data is especially useful.
- **Missing an API operation?** Describe what you're trying to do and link to
  the relevant Lightfield documentation. Discuss changes to public types or
  method signatures before investing in a large patch.
- **Improving documentation?** A focused pull request is welcome. The README
  doubles as crate documentation, so Rust snippets there run as doctests.
- **Found a possible vulnerability?** Follow the [security policy](SECURITY.md)
  before opening an issue or pull request.

Keep real API keys, workspace identifiers, CRM data, webhook URLs and raw logs
out of issues, screenshots, fixtures and commits. Replace them with invented
examples such as `con_example` and `jo@example.test`.

## Run the client locally

Clone your fork or a checkout you can access, then create a branch from
`main`. Run commands from the repository root. Rustup uses
[the pinned toolchain](rust-toolchain.toml). The inventory checks also use
[the pinned Node.js version](.node-version).

```sh
cargo run --locked --example pagination
cargo test --locked --test http_contract
```

The example and tests use local fixtures. No Lightfield account or API key
is needed. The README's first workspace read is a separate, live example.

## Add a regression test

Put the smallest failing case in the closest integration suite. For example,
a pagination fix belongs in [the HTTP contracts](tests/http_contract.rs).
Use [the loopback server](tests/common/mod.rs) to return an empty page with a
nonzero `totalCount`, then a page with one visible record. Check the offsets
the client sent as well as the record it returned.

For a write, check the request body and the number of attempts. A dropped
response can leave the outcome unknown. Keep replay decisions with the caller.
Keep fixtures synthetic and examples safe to run in CI. If you add an
integration suite, register it in [the test inventory](tests/test-inventory.json).

## Before opening a pull request

Run the checks relevant to your change. The [CI workflow](.github/workflows/client.yml)
also unpacks the crate and runs its tests and examples outside the checkout.

```sh
cargo fmt --all --check
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --locked
node --test scripts/tests/check-test-inventory.test.mjs
node scripts/check-test-inventory.mjs --milestone M1
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
cargo package --locked
```

Run the packaging check after committing your changes locally. If you change
a dependency, include the corresponding `Cargo.lock` update. Keep the client
buildable on its own. Only the maintainer publishes releases to crates.io.

Explain what changed for callers, how you verified it and what you couldn't
test. Update [the unreleased changes](CHANGELOG.md#unreleased) for user-visible
changes. Call out compatibility concerns, especially changes to public enums,
request fields, error handling or the supported Rust version.

## Contribution license

By submitting a contribution, you agree to make it available under the
project's dual license, [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE),
at the recipient's option. Only submit work you have permission to contribute.
