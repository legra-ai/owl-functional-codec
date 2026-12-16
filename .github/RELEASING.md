# Release policy

Cargo is the version authority. The active [CI workflow](workflows/ci.yml)
uses the shared Legra tested-main release writer and publisher.

The first publishable Cargo version is 0.0.1. The shared planner preserves the
current version when no release tag exists; it does not invent the initial
version. Later alpha releases plan and prepare patch bumps automatically,
including features and breaking changes. Keep accurate Conventional Commit
breaking markers. Minor and major releases require explicit owner approval of
the exact version and scope in the release-approval environment.

Preparation is read-only outside main. On main, the release writer selects the
revision and Cargo version; CI tests that revision, including the freshly
extracted Cargo package (`scripts/test_package.py`). Only after those checks
pass may the publisher tag that same revision and publish the same crate
version. The GitHub release remains a draft until registry publication
succeeds. No manual tagging or direct Cargo publishing replaces this workflow.

Required standard organization secrets are CRATES_IO_TOKEN,
RELEASE_WRITER_APP_ID and RELEASE_WRITER_APP_KEY, selected for this repository.
Their values are never copied into source or logs. The release-writer App must
also cover this repository.
