# Security policy

## Reporting a vulnerability

Please keep vulnerability details out of public issues, pull requests and
commit messages. This includes suspected credential leaks, unexpected writes
and exposure of restricted records.

1. Open the [repository security page](https://github.com/lexsf/lightfield-client/security).
   If **Report a vulnerability** is available, use it to send a private report.
2. If the button is unavailable, [open a blank issue](https://github.com/lexsf/lightfield-client/issues/new)
   titled **Private contact requested**. Ask [@lexsf](https://github.com/lexsf)
   for a private channel. Leave out the subject, technical details and your
   contact information. The request and your GitHub username are visible to
   everyone who can read the repository.
3. Share details only through the private channel. If you already have a
   private way to reach the maintainer, you can use it directly.

## What helps reproduce the issue

- The affected client version or commit and the Rust version.
- The operation, the behavior you expected and the impact you observed.
- Minimal reproduction steps using invented data and a local test server.
  For a request handling issue, a small test using the
  [loopback fixtures](tests/common/mod.rs) is especially helpful.

Keep real API keys, webhook URLs, permission headers, customer data and raw
request or response logs out of the report. Do not perform live writes or
access someone else's records to demonstrate an issue.

## Scope and follow-up

This policy covers the Rust client maintained by [Lexi Viripaeff](https://github.com/lexsf).
For a problem in the hosted Lightfield service, contact the service provider
directly. Avoid sharing private workspace details in this repository.

The client is in development. Security fixes target `main`. There are no
maintained release branches yet. The maintainer will review the report,
investigate with synthetic data and coordinate disclosure with the reporter.
Please allow time to prepare a fix before publishing details.
