# Synthetic HTTP fixtures

These fixtures contain invented IDs and values. They exercise the documented
Lightfield API `2026-03-01` wire shapes without contacting the service.

- `definitions.json`: dynamic field keys, camel-case metadata, and an unknown field type.
- `restricted.json`: a restricted record, whose absent fields must not become empty data.

The tests additionally construct small response bodies in Rust for auth, records,
pagination, lifecycle responses, and deliberately invalid/error responses. Requests
are captured by a real loopback HTTP server before a reply, delay, or disconnect.

Contract references: [record operations](https://docs.lightfield.app/using-the-api/manage-records/),
[field definitions](https://docs.lightfield.app/using-the-api/fields-and-relationships/),
[members](https://docs.lightfield.app/using-the-api/members/),
[restricted records](https://docs.lightfield.app/api/resources/account/methods/retrieve/),
and [pagination and filters](https://docs.lightfield.app/using-the-api/list-endpoints/).
