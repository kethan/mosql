//! Transaction staging (SPEC §4.1).
//!
//! Mutations are staged, never applied. `commit()` frames them into one
//! checksummed WAL record, fsyncs, and only then touches the collections.
//! Dropping an uncommitted `Transaction` is a rollback with zero I/O.

use crate::json::Json;
use crate::DbError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpKind {
    Insert = 1,
    UpdateOne = 2,
    DeleteOne = 3,
}

/// One staged operation. `payload` is the document for insert, `{id, sets}`
/// for update, `{id}` for delete.
#[derive(Debug, Clone)]
pub struct StagedOp {
    pub kind: OpKind,
    pub coll: String,
    pub payload: Json,
}

/// Borrowed staging area. The lifetime is the point: you cannot commit a
/// `Transaction` while the `Db` is being mutated through another path.
pub struct Transaction<'a> {
    pub(crate) db: &'a mut crate::store::Db,
    pub(crate) ops: Vec<StagedOp>,
    pub(crate) done: bool,
}

impl<'a> Transaction<'a> {
    pub fn insert(&mut self, coll: &str, doc: Json) -> Result<(), DbError> {
        self.push(OpKind::Insert, coll, doc)
    }
    pub fn update_one(
        &mut self,
        coll: &str,
        id: Json,
        sets: &[(String, Json)],
    ) -> Result<(), DbError> {
        let mut flat = Vec::with_capacity(sets.len() * 2);
        for (k, v) in sets {
            flat.push(Json::Str(k.clone()));
            flat.push(v.clone());
        }
        self.push(
            OpKind::UpdateOne,
            coll,
            Json::Obj(vec![("id".to_string(), id), ("sets".to_string(), Json::Arr(flat))]),
        )
    }
    pub fn delete_one(&mut self, coll: &str, id: Json) -> Result<(), DbError> {
        self.push(OpKind::DeleteOne, coll, Json::Obj(vec![("id".to_string(), id)]))
    }
    fn push(&mut self, kind: OpKind, coll: &str, payload: Json) -> Result<(), DbError> {
        if self.done {
            return Err(DbError::InvalidFilter("transaction already finished".into()));
        }
        if coll.len() > 255 {
            return Err(DbError::UnsupportedField(format!("collection name too long: {}", coll)));
        }
        self.ops.push(StagedOp { kind, coll: coll.to_string(), payload });
        Ok(())
    }

    /// One WAL frame, one fsync, then visible (SPEC §4.1 R2/R3).
    pub fn commit(self) -> Result<usize, DbError> {
        let ops = self.ops;
        let db = self.db;
        db.commit_ops(&ops)
    }

    /// Explicit rollback; equivalent to dropping the value.
    pub fn rollback(self) {}
}
