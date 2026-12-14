# Changelog

This log tracks changes that matter to users of `lightfield-client`.

## Unreleased

### Added

- An asynchronous Rust client for the Lightfield `2026-03-01` API with
  credential validation, custom object discovery, and schema reads.
- Paginated record and member reads. Queries can advance across empty pages,
  and callers can distinguish restricted records from readable records.
- Typed create, update, trash and restore requests. Callers can inspect
  prepared payloads and distinguish an omitted field from a cleared field.
- Workspace configuration for custom types, fields, relationships, pipelines
  and automations, including pipeline impact previews.
- Structured errors and response metadata for handling cancellation,
  rate limits and uncertain write outcomes.
- Nine local examples covering authentication, reads, pagination, payload
  construction, error handling and configuration.

### Compatibility

The minimum supported Rust version is 1.100. The crate is unpublished.
See the [setup instructions](README.md#getting-started) to use a local checkout.
