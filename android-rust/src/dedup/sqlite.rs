//! Optional persistent SQLite index for staged duplicate evidence.
use rusqlite::{params, Connection, OptionalExtension};
use super::{DedupReport, MediaFingerprint};

/// Local database used to cache fingerprints and review scores.
pub struct SqliteIndex { connection: Connection }

impl SqliteIndex {
    /// Open or create a local index file.
    pub fn open(path: &std::path::Path) -> rusqlite::Result<Self> {
        let connection = Connection::open(path)?;
        Self::from_connection(connection)
    }

    /// Create an in-memory index, primarily for tests.
    pub fn open_memory() -> rusqlite::Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(connection: Connection) -> rusqlite::Result<Self> {
        connection.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS media_fingerprints (
                 path TEXT PRIMARY KEY, blake3 TEXT NOT NULL, size_bytes INTEGER NOT NULL,
                 fingerprint_json TEXT NOT NULL, updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             CREATE INDEX IF NOT EXISTS media_fingerprints_hash ON media_fingerprints(size_bytes, blake3);
             CREATE TABLE IF NOT EXISTS duplicate_scores (
                 left_path TEXT NOT NULL, right_path TEXT NOT NULL, score REAL NOT NULL,
                 reason TEXT NOT NULL, evidence_json TEXT NOT NULL,
                 PRIMARY KEY(left_path, right_path)
             );"
        )?;
        Ok(Self { connection })
    }

    /// Insert or update one fingerprint.
    pub fn put(&self, fingerprint: &MediaFingerprint) -> rusqlite::Result<()> {
        let json = serde_json::to_string(fingerprint).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        self.connection.execute(
            "INSERT INTO media_fingerprints(path, blake3, size_bytes, fingerprint_json) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(path) DO UPDATE SET blake3=excluded.blake3, size_bytes=excluded.size_bytes,
             fingerprint_json=excluded.fingerprint_json, updated_at=CURRENT_TIMESTAMP",
            params![fingerprint.path, fingerprint.blake3, fingerprint.size_bytes as i64, json],
        )?;
        Ok(())
    }

    /// Load all valid cached fingerprints.
    pub fn all(&self) -> rusqlite::Result<Vec<MediaFingerprint>> {
        let mut statement = self.connection.prepare("SELECT fingerprint_json FROM media_fingerprints ORDER BY path")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|row| {
            let value = row?;
            serde_json::from_str(&value).map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
        }).collect()
    }

    /// Persist explainable grouped pair scores.
    pub fn store_report(&self, report: &DedupReport) -> rusqlite::Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute("DELETE FROM duplicate_scores", [])?;
        for pair in &report.grouped_pairs {
            let evidence = serde_json::to_string(&pair.evidence).map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            transaction.execute(
                "INSERT OR REPLACE INTO duplicate_scores(left_path,right_path,score,reason,evidence_json) VALUES (?1,?2,?3,?4,?5)",
                params![pair.left, pair.right, pair.score, pair.reason, evidence],
            )?;
        }
        transaction.commit()
    }

    /// Read a stored explanation for one pair.
    pub fn score(&self, left: &str, right: &str) -> rusqlite::Result<Option<(f64, String, String)>> {
        self.connection.query_row(
            "SELECT score, reason, evidence_json FROM duplicate_scores WHERE left_path=?1 AND right_path=?2",
            params![left, right],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional()
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn persists_pair_score_and_explanation() {
        let index = SqliteIndex::open_memory().unwrap();
        let pair = super::super::DuplicatePair {
            left: "a.mp4".into(),
            right: "b.mp4".into(),
            score: 1.0,
            reason: "exact BLAKE3".into(),
            evidence: super::super::PairEvidence {
                exact_blake3_match: true,
                edge_hash_match: true,
                matching_frames: 0,
                frame_distances: Vec::new(),
                median_frame_distance: None,
                audio_hamming_distance: None,
                video_similarity: 1.0,
                audio_similarity: 1.0,
                duration_similarity: 1.0,
                container_metadata_similarity: 1.0,
                filename_similarity: 0.0,
            },
        };
        let report = DedupReport {
            exact_duplicate_pairs: 1,
            candidate_pairs: 1,
            grouped_pairs: vec![pair],
            clusters: Vec::new(),
        };
        index.store_report(&report).unwrap();
        let (score, reason, evidence) = index.score("a.mp4", "b.mp4").unwrap().unwrap();
        assert_eq!(score, 1.0);
        assert_eq!(reason, "exact BLAKE3");
        assert!(evidence.contains("exact_blake3_match"));
    }

    #[test]
    fn persists_fingerprints_and_pair_scores() {
        let index = SqliteIndex::open_memory().unwrap();
        let fingerprint = MediaFingerprint {
            path: "a.mp4".into(), filename: "a.mp4".into(), size_bytes: 10, container: "mp4".into(),
            duration_ms: Some(1_000), has_video: false, has_audio: false, blake3: "hash".into(),
            edge_hash: "edge".into(), frames: Vec::new(), audio: None, metadata_signature: String::new(),
        };
        index.put(&fingerprint).unwrap();
        assert_eq!(index.all().unwrap().len(), 1);
    }
}
