//! AetherCut Intermediate Representation (IR):
//! Exact rational ticks (7_056_000_000 ticks/sec, i128 arithmetic),
//! declarative ProjectDocument, DAG validation, OCC transactions, and undo tree.

pub const TICKS_PER_SEC: i64 = 7_056_000_000;
pub type Tick = i64;
