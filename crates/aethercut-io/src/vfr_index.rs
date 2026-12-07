//! Mandatory VFR-PTS SQLite Index (`WAL` mode).
//!
//! Scans packet headers once on import (without decoding) and stores exact
//! `(pts_tick, dts_tick, is_keyframe)` entries per asset so VFR screencasts
//! (OBS, Zoom, Teams, macOS, iPhone) map deterministically onto a CFR timeline
//! via Nearest-Previous-PTS Hold.

use aethercut_ir::Tick;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IndexError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("no frame index entries found for asset '{0}'")]
    AssetNotIndexed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameIndexEntry {
    pub packet_idx: i64,
    pub pts_tick: Tick,
    pub dts_tick: Tick,
    pub is_keyframe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLookup {
    /// Exact frame entry to hold at `target_tick` (nearest previous PTS <= target_tick).
    pub target: FrameIndexEntry,
    /// Nearest preceding keyframe entry (where decoding must start).
    pub seek_keyframe: FrameIndexEntry,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VfrAnalysis {
    pub frame_count: usize,
    pub is_vfr: bool,
    pub median_delta_ticks: Tick,
    pub min_delta_ticks: Tick,
    pub max_delta_ticks: Tick,
}

/// Persistent SQLite WAL store for packet-level frame indices.
pub struct FrameIndexStore {
    conn: Connection,
}

impl FrameIndexStore {
    pub fn open(db_path: impl AsRef<Path>) -> Result<Self, IndexError> {
        if let Some(parent) = db_path.as_ref().parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let conn = Connection::open(db_path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, IndexError> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self, IndexError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS frame_index (
                asset_hash TEXT NOT NULL,
                stream_idx INTEGER NOT NULL,
                packet_idx INTEGER NOT NULL,
                pts_tick INTEGER NOT NULL,
                dts_tick INTEGER NOT NULL,
                is_keyframe INTEGER NOT NULL,
                PRIMARY KEY (asset_hash, stream_idx, packet_idx)
            );
            CREATE INDEX IF NOT EXISTS idx_frame_pts
                ON frame_index (asset_hash, stream_idx, pts_tick);
            CREATE INDEX IF NOT EXISTS idx_frame_keyframe
                ON frame_index (asset_hash, stream_idx, is_keyframe, pts_tick);",
        )?;
        Ok(Self { conn })
    }

    pub fn is_indexed(&self, asset_hash: &str, stream_idx: i32) -> Result<bool, IndexError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(1) FROM frame_index WHERE asset_hash = ?1 AND stream_idx = ?2",
            params![asset_hash, stream_idx],
            |r| r.get(0),
        )?;
        Ok(count > 0)
    }

    pub fn store_entries(
        &mut self,
        asset_hash: &str,
        stream_idx: i32,
        entries: &[FrameIndexEntry],
    ) -> Result<(), IndexError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM frame_index WHERE asset_hash = ?1 AND stream_idx = ?2",
            params![asset_hash, stream_idx],
        )?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO frame_index (asset_hash, stream_idx, packet_idx, pts_tick, dts_tick, is_keyframe)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for e in entries {
                stmt.execute(params![
                    asset_hash,
                    stream_idx,
                    e.packet_idx,
                    e.pts_tick,
                    e.dts_tick,
                    if e.is_keyframe { 1i32 } else { 0i32 }
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Nearest-Previous-PTS Hold lookup (clamped to first frame if `target_tick` precedes stream start).
    pub fn lookup_nearest_previous(
        &self,
        asset_hash: &str,
        stream_idx: i32,
        target_tick: Tick,
    ) -> Result<FrameLookup, IndexError> {
        let target_opt = self.query_one(
            "SELECT packet_idx, pts_tick, dts_tick, is_keyframe
             FROM frame_index
             WHERE asset_hash = ?1 AND stream_idx = ?2 AND pts_tick <= ?3
             ORDER BY pts_tick DESC LIMIT 1",
            params![asset_hash, stream_idx, target_tick],
        )?;

        let target = match target_opt {
            Some(e) => e,
            None => self
                .query_one(
                    "SELECT packet_idx, pts_tick, dts_tick, is_keyframe
                     FROM frame_index
                     WHERE asset_hash = ?1 AND stream_idx = ?2
                     ORDER BY pts_tick ASC LIMIT 1",
                    params![asset_hash, stream_idx],
                )?
                .ok_or_else(|| IndexError::AssetNotIndexed(asset_hash.to_string()))?,
        };

        let seek_keyframe = self
            .query_one(
                "SELECT packet_idx, pts_tick, dts_tick, is_keyframe
                 FROM frame_index
                 WHERE asset_hash = ?1 AND stream_idx = ?2 AND is_keyframe = 1 AND pts_tick <= ?3
                 ORDER BY pts_tick DESC LIMIT 1",
                params![asset_hash, stream_idx, target.pts_tick],
            )?
            .unwrap_or(target);

        Ok(FrameLookup {
            target,
            seek_keyframe,
        })
    }

    fn query_one<P: rusqlite::Params>(
        &self,
        sql: &str,
        params: P,
    ) -> Result<Option<FrameIndexEntry>, IndexError> {
        let mut stmt = self.conn.prepare_cached(sql)?;
        let mut rows = stmt.query(params)?;
        if let Some(row) = rows.next()? {
            Ok(Some(FrameIndexEntry {
                packet_idx: row.get(0)?,
                pts_tick: row.get(1)?,
                dts_tick: row.get(2)?,
                is_keyframe: row.get::<_, i32>(3)? != 0,
            }))
        } else {
            Ok(None)
        }
    }
}

/// Analyze sorted PTS timestamps to determine whether a stream is Variable Frame Rate (VFR).
pub fn analyze_vfr(entries: &[FrameIndexEntry]) -> VfrAnalysis {
    if entries.len() < 3 {
        return VfrAnalysis {
            frame_count: entries.len(),
            is_vfr: false,
            median_delta_ticks: 0,
            min_delta_ticks: 0,
            max_delta_ticks: 0,
        };
    }
    let mut pts_sorted: Vec<Tick> = entries.iter().map(|e| e.pts_tick).collect();
    pts_sorted.sort_unstable();
    let mut deltas: Vec<Tick> = pts_sorted
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|&d| d > 0)
        .collect();
    if deltas.is_empty() {
        return VfrAnalysis {
            frame_count: entries.len(),
            is_vfr: false,
            median_delta_ticks: 0,
            min_delta_ticks: 0,
            max_delta_ticks: 0,
        };
    }
    deltas.sort_unstable();
    let median = deltas[deltas.len() / 2];
    let min_d = deltas[0];
    let max_d = deltas[deltas.len() - 1];
    // Flag as VFR if > 5% of frame deltas deviate by more than 10% from median
    let tol = (median / 10).max(1);
    let outliers = deltas.iter().filter(|&&d| (d - median).abs() > tol).count();
    let is_vfr = (outliers * 20) > deltas.len();
    VfrAnalysis {
        frame_count: entries.len(),
        is_vfr,
        median_delta_ticks: median,
        min_delta_ticks: min_d,
        max_delta_ticks: max_d,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aethercut_ir::TICKS_PER_MS;

    #[test]
    fn vfr_detection_and_nearest_previous_lookup() {
        let mut store = FrameIndexStore::open_in_memory().unwrap();
        let entries = vec![
            FrameIndexEntry { packet_idx: 0, pts_tick: 0, dts_tick: 0, is_keyframe: true },
            FrameIndexEntry { packet_idx: 1, pts_tick: 33 * TICKS_PER_MS, dts_tick: 33 * TICKS_PER_MS, is_keyframe: false },
            FrameIndexEntry { packet_idx: 2, pts_tick: 150 * TICKS_PER_MS, dts_tick: 150 * TICKS_PER_MS, is_keyframe: false },
            FrameIndexEntry { packet_idx: 3, pts_tick: 300 * TICKS_PER_MS, dts_tick: 300 * TICKS_PER_MS, is_keyframe: true },
            FrameIndexEntry { packet_idx: 4, pts_tick: 333 * TICKS_PER_MS, dts_tick: 333 * TICKS_PER_MS, is_keyframe: false },
        ];
        let vfr = analyze_vfr(&entries);
        assert!(vfr.is_vfr, "expected VFR detection");

        store.store_entries("hash1", 0, &entries).unwrap();
        // Querying 200 ms must hold frame 2 (150 ms) and seek from keyframe 0
        let hit = store.lookup_nearest_previous("hash1", 0, 200 * TICKS_PER_MS).unwrap();
        assert_eq!(hit.target.packet_idx, 2);
        assert_eq!(hit.seek_keyframe.packet_idx, 0);

        // Querying 340 ms must hold frame 4 (333 ms) and seek from keyframe 3
        let hit2 = store.lookup_nearest_previous("hash1", 0, 340 * TICKS_PER_MS).unwrap();
        assert_eq!(hit2.target.packet_idx, 4);
        assert_eq!(hit2.seek_keyframe.packet_idx, 3);
    }
}
