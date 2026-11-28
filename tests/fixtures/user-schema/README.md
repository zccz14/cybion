These SQL files contain schema only, never user rows. Schema 65 was captured
from a deployed v0.7.3 database; 66 applies the search-source migration to it.

Released snapshots are immutable. CI rejects changes or deletions. For a schema
change, increment USER_SCHEMA_VERSION, add the migration, and add a new numbered
SQL snapshot. Keep the previous files. The highest snapshot version must match
USER_SCHEMA_VERSION.

The Rust test opens every snapshot, runs the production migration, and checks
that every current table/column has the same type, nullability, default and
primary-key position as a fresh database. Unused legacy columns may remain.
Keeping a snapshot at the current version also detects a field added without a
version bump: the migration fast path leaves that snapshot unchanged.
