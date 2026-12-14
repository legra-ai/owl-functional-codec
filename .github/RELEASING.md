# Release policy

Use Cargo as the version authority and the Legra shared tested-main release
workflow. The reference workflow for this crate is [ci.rust.yml](ci.rust.yml).
Activate it as the CI workflow with the first publishable implementation,
its locked Rust tests and package checks, and the standard release credentials.
The current documentation CI runs without a Cargo package.

The shared workflow plans patch releases during alpha. Minor and major
releases require explicit owner approval of the version and release scope.
The release writer prepares a revision, CI tests that revision, and the
publisher tags and publishes the tested package.
