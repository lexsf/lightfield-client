# Public API review for 0.1.0

This review covers the Rust surface and synthetic HTTP contracts for the
`2026-03-01` protocol. It does not certify a hosted workspace. See the
[getting started guide](../README.md) for runnable examples.

## Compatibility findings

- **Pagination.** Record, member and automation queries now share page
  arithmetic. The only new public methods are `MemberQuery::limit`,
  `offset` and `advance`. The `AutomationListQuery` alias inherits them.
  Keep filters and the requested page size across empty pages. A changing
  result set can still make offset pagination skip or repeat records.
- **Names.** Keep `Target` for record operations and `ConfigTarget` for
  workspace administration. The two `definitions` methods return different
  schema views. Keeping both avoids a migration for existing callers.
- **Errors.** HTTP callers can branch on `ClientError` and inspect metadata.
  Configuration errors additionally preserve partial-write evidence. Local
  query and mutation validators return strings. Treat those strings as
  diagnostic text. Replacing them with typed errors would change signatures.
- **Service evolution.** Open response models retain additional properties.
  Automation readers preserve unrecognized tags in `Published::Unknown`.
  A known tag with malformed data still fails decoding. Preserve these cases
  in tests when supporting another protocol date.
- **Rust evolution.** Downstream code can exhaustively match public enums
  such as `ClientError` and build request structs with literals. Adding
  variants or required fields can break compilation. Before a stable release,
  decide which types should allow future expansion and document any migration
  before adding `#[non_exhaustive]`. This review leaves those types intact.

## Verification before release

1. Run the [repository checks](../README.md#tests-and-independent-packaging)
   on Rust 1.100. Compile the quickstart in a separate application against
   the unpacked crate to catch missing dependencies.
2. Review `RUSTDOCFLAGS="-W missing-docs" cargo doc --locked --no-deps`.
   Public types and operations have descriptions. Prioritize remaining
   field and variant documentation where omission, permissions or side
   effects change the meaning of a request.
3. Keep CI examples credential-free. Verify any claims about hosted scopes,
   write replay or service version changes separately in an authorized
   test workspace.
