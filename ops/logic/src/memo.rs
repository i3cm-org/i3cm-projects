//! A handle that remembers what it read, for one call of a hook or operation.
//!
//! The kernel's cost of `get` grows with the references of the object it answers, and the checks
//! of a plan read the same project, step and dependency again for every entry they look at. A
//! `Memo` answers a repeated `get`, `ends` or `rooms` from what it read before. Every write through
//! it, or through a carrier handle it handed out, forgets everything: a write runs hooks that may
//! change any object. Reads that failed are not remembered. A memo serves one handle, with that
//! handle's rights; another identity gets a memo of its own.

use super::Host;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::BTreeMap;

type EndsKey = (String, String, u32, u32);

pub(crate) struct Memo<'a> {
    inner: &'a dyn Host,
    gets: RefCell<BTreeMap<String, Value>>,
    ends: RefCell<BTreeMap<EndsKey, Vec<String>>>,
    rooms: RefCell<Option<Value>>,
}

impl<'a> Memo<'a> {
    pub(crate) fn new(inner: &'a dyn Host) -> Self {
        Memo {
            inner,
            gets: RefCell::new(BTreeMap::new()),
            ends: RefCell::new(BTreeMap::new()),
            rooms: RefCell::new(None),
        }
    }

    /// Forgets everything read so far.
    pub(crate) fn forget(&self) {
        self.gets.borrow_mut().clear();
        self.ends.borrow_mut().clear();
        self.rooms.borrow_mut().take();
    }
}

impl Host for Memo<'_> {
    fn me(&self) -> String {
        self.inner.me()
    }
    fn get(&self, id: &str) -> Result<Value, String> {
        if let Some(v) = self.gets.borrow().get(id) {
            return Ok(v.clone());
        }
        let v = self.inner.get(id)?;
        self.gets.borrow_mut().insert(id.to_string(), v.clone());
        Ok(v)
    }
    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String> {
        let key = (id.to_string(), end.to_string(), offset, limit);
        if let Some(v) = self.ends.borrow().get(&key) {
            return Ok(v.clone());
        }
        let v = self.inner.ends(id, end, offset, limit)?;
        self.ends.borrow_mut().insert(key, v.clone());
        Ok(v)
    }
    fn query(&self, t: &str, filter: &Value) -> Result<Value, String> {
        self.inner.query(t, filter)
    }
    fn order(&self, ops: &Value) -> Result<Value, String> {
        let out = self.inner.order(ops);
        self.forget();
        out
    }
    fn rooms(&self) -> Result<Value, String> {
        if let Some(v) = self.rooms.borrow().as_ref() {
            return Ok(v.clone());
        }
        let v = self.inner.rooms()?;
        self.rooms.borrow_mut().replace(v.clone());
        Ok(v)
    }
    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.inner.may(id, art)
    }
    fn room_children(&self, room: &str, limit: u32, cursor: &str) -> Result<Value, String> {
        self.inner.room_children(room, limit, cursor)
    }
    fn blockers(&self, ids: &[String]) -> Result<Value, String> {
        self.inner.blockers(ids)
    }
    fn system(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Forgetting {
            inner: self.inner.system()?,
            memo: self,
        }))
    }
    fn clerk(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Forgetting {
            inner: self.inner.clerk()?,
            memo: self,
        }))
    }
    fn now(&self) -> String {
        self.inner.now()
    }
}

/// A carrier handle a `Memo` handed out: it reads without remembering, and each write makes the
/// memo forget, as a write through the memo does.
struct Forgetting<'s, 'a> {
    inner: Box<dyn Host + 's>,
    memo: &'s Memo<'a>,
}

impl Host for Forgetting<'_, '_> {
    fn me(&self) -> String {
        self.inner.me()
    }
    fn get(&self, id: &str) -> Result<Value, String> {
        self.inner.get(id)
    }
    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String> {
        self.inner.ends(id, end, offset, limit)
    }
    fn query(&self, t: &str, filter: &Value) -> Result<Value, String> {
        self.inner.query(t, filter)
    }
    fn order(&self, ops: &Value) -> Result<Value, String> {
        let out = self.inner.order(ops);
        self.memo.forget();
        out
    }
    fn rooms(&self) -> Result<Value, String> {
        self.inner.rooms()
    }
    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.inner.may(id, art)
    }
    fn room_children(&self, room: &str, limit: u32, cursor: &str) -> Result<Value, String> {
        self.inner.room_children(room, limit, cursor)
    }
    fn blockers(&self, ids: &[String]) -> Result<Value, String> {
        self.inner.blockers(ids)
    }
    fn system(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Forgetting {
            inner: self.inner.system()?,
            memo: self.memo,
        }))
    }
    fn clerk(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Forgetting {
            inner: self.inner.clerk()?,
            memo: self.memo,
        }))
    }
    fn now(&self) -> String {
        self.inner.now()
    }
}
