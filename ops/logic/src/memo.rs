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
type WithKey = (String, Vec<String>);

pub(crate) struct Memo<'a> {
    inner: &'a dyn Host,
    gets: RefCell<BTreeMap<String, Value>>,
    withs: RefCell<BTreeMap<WithKey, Value>>,
    ends: RefCell<BTreeMap<EndsKey, Vec<String>>>,
    rooms: RefCell<Option<Value>>,
    seats: RefCell<BTreeMap<String, Value>>,
}

impl<'a> Memo<'a> {
    pub(crate) fn new(inner: &'a dyn Host) -> Self {
        Memo {
            inner,
            gets: RefCell::new(BTreeMap::new()),
            withs: RefCell::new(BTreeMap::new()),
            ends: RefCell::new(BTreeMap::new()),
            rooms: RefCell::new(None),
            seats: RefCell::new(BTreeMap::new()),
        }
    }

    /// Forgets everything read so far.
    pub(crate) fn forget(&self) {
        self.gets.borrow_mut().clear();
        self.withs.borrow_mut().clear();
        self.ends.borrow_mut().clear();
        self.rooms.borrow_mut().take();
        self.seats.borrow_mut().clear();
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
    fn get_with(&self, id: &str, ends: &[&str]) -> Result<Value, String> {
        // a full view read before holds every end
        if let Some(v) = self.gets.borrow().get(id) {
            return Ok(v.clone());
        }
        let key = (id.to_string(), ends.iter().map(|e| e.to_string()).collect());
        if let Some(v) = self.withs.borrow().get(&key) {
            return Ok(v.clone());
        }
        let v = self.inner.get_with(id, ends)?;
        self.withs.borrow_mut().insert(key, v.clone());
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
    fn seat_holders(&self, room: &str) -> Result<Value, String> {
        if let Some(v) = self.seats.borrow().get(room) {
            return Ok(v.clone());
        }
        let v = self.inner.seat_holders(room)?;
        self.seats.borrow_mut().insert(room.to_string(), v.clone());
        Ok(v)
    }
    fn seats_of(&self, carrier: &str) -> Result<Value, String> {
        self.inner.seats_of(carrier)
    }
    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.inner.may(id, art)
    }
    fn room_protection(&self, room: &str) -> Result<Value, String> {
        self.inner.room_protection(room)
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
    fn get_with(&self, id: &str, ends: &[&str]) -> Result<Value, String> {
        self.inner.get_with(id, ends)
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
    fn seat_holders(&self, room: &str) -> Result<Value, String> {
        self.inner.seat_holders(room)
    }
    fn seats_of(&self, carrier: &str) -> Result<Value, String> {
        self.inner.seats_of(carrier)
    }
    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.inner.may(id, art)
    }
    fn room_protection(&self, room: &str) -> Result<Value, String> {
        self.inner.room_protection(room)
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;

    /// A stand-in for the kernel that counts its reads and fails on demand.
    #[derive(Default)]
    struct Stub {
        gets: Cell<usize>,
        ends: Cell<usize>,
        rooms: Cell<usize>,
        seats: Cell<usize>,
        orders: Cell<usize>,
        fail_reads: Cell<bool>,
        fail_orders: Cell<bool>,
    }

    impl Stub {
        fn reads(&self) -> (usize, usize, usize) {
            (self.gets.get(), self.ends.get(), self.rooms.get())
        }
        fn read(&self, counter: &Cell<usize>) -> Result<(), String> {
            counter.set(counter.get() + 1);
            if self.fail_reads.get() {
                return Err("{\"error\":\"host.failed\"}".to_string());
            }
            Ok(())
        }
    }

    /// A handle on the stand-in; its carrier handles share the counters.
    struct Handle<'a>(&'a Stub);

    impl Host for Handle<'_> {
        fn me(&self) -> String {
            "me".into()
        }
        fn get(&self, id: &str) -> Result<Value, String> {
            self.0.read(&self.0.gets)?;
            Ok(json!({ "id": id, "n": self.0.gets.get() }))
        }
        fn ends(&self, id: &str, end: &str, _: u32, _: u32) -> Result<Vec<String>, String> {
            self.0.read(&self.0.ends)?;
            Ok(vec![format!("{id}:{end}:{}", self.0.ends.get())])
        }
        fn query(&self, _: &str, _: &Value) -> Result<Value, String> {
            Ok(json!({ "items": [] }))
        }
        fn order(&self, _: &Value) -> Result<Value, String> {
            self.0.orders.set(self.0.orders.get() + 1);
            if self.0.fail_orders.get() {
                return Err("{\"error\":\"order.refused\"}".to_string());
            }
            Ok(json!({}))
        }
        fn rooms(&self) -> Result<Value, String> {
            self.0.read(&self.0.rooms)?;
            Ok(json!({ "n": self.0.rooms.get() }))
        }
        fn may(&self, _: &str, _: &str) -> Result<bool, String> {
            Ok(true)
        }
        fn room_children(&self, _: &str, _: u32, _: &str) -> Result<Value, String> {
            Ok(json!({ "items": [] }))
        }
        fn blockers(&self, _: &[String]) -> Result<Value, String> {
            Ok(json!({ "items": [] }))
        }
        fn seat_holders(&self, _: &str) -> Result<Value, String> {
            self.0.read(&self.0.seats)?;
            Ok(json!({ "seats": [], "n": self.0.seats.get() }))
        }
        fn seats_of(&self, _: &str) -> Result<Value, String> {
            Ok(json!({ "seats": [] }))
        }
        fn room_protection(&self, room: &str) -> Result<Value, String> {
            Ok(json!({ "id": room, "protected": false, "protectedBy": null }))
        }
        fn system(&self) -> Result<Box<dyn Host + '_>, String> {
            Ok(Box::new(Handle(self.0)))
        }
        fn clerk(&self) -> Result<Box<dyn Host + '_>, String> {
            Ok(Box::new(Handle(self.0)))
        }
    }

    /// Reads `get`, `ends` and `rooms` once each through `m`.
    fn read_all(m: &Memo) {
        m.get("a").unwrap();
        m.ends("a", "room", 0, 1).unwrap();
        m.rooms().unwrap();
    }

    #[test]
    fn a_repeated_read_is_answered_from_memory() {
        let stub = Stub::default();
        let h = Handle(&stub);
        let m = Memo::new(&h);
        let first = m.get("a").unwrap();
        assert_eq!(m.get("a").unwrap(), first);
        assert_eq!(stub.gets.get(), 1);
        // another object is a read of its own
        m.get("b").unwrap();
        assert_eq!(stub.gets.get(), 2);
        let ends = m.ends("a", "room", 0, 1).unwrap();
        assert_eq!(m.ends("a", "room", 0, 1).unwrap(), ends);
        assert_eq!(stub.ends.get(), 1);
        // another end or another page is a read of its own
        m.ends("a", "stepProject", 0, 1).unwrap();
        m.ends("a", "room", 1, 1).unwrap();
        assert_eq!(stub.ends.get(), 3);
        let rooms = m.rooms().unwrap();
        assert_eq!(m.rooms().unwrap(), rooms);
        assert_eq!(stub.rooms.get(), 1);
    }

    #[test]
    fn an_order_forgets_everything() {
        let stub = Stub::default();
        let h = Handle(&stub);
        let m = Memo::new(&h);
        read_all(&m);
        m.order(&json!([])).unwrap();
        read_all(&m);
        assert_eq!(stub.reads(), (2, 2, 2));
        // also an order that fails: part of it may have run hooks before it was refused
        stub.fail_orders.set(true);
        assert!(m.order(&json!([])).is_err());
        read_all(&m);
        assert_eq!(stub.reads(), (3, 3, 3));
        read_all(&m);
        assert_eq!(stub.reads(), (3, 3, 3));
    }

    #[test]
    fn an_order_through_a_carrier_handle_forgets_everything() {
        let stub = Stub::default();
        let h = Handle(&stub);
        let m = Memo::new(&h);
        read_all(&m);
        {
            let sys = m.system().unwrap();
            // the carrier handle reads without remembering
            sys.get("a").unwrap();
            sys.get("a").unwrap();
            assert_eq!(stub.gets.get(), 3);
            sys.order(&json!([])).unwrap();
        }
        read_all(&m);
        assert_eq!(stub.reads(), (4, 2, 2));
        {
            let clerk = m.clerk().unwrap();
            clerk.order(&json!([])).unwrap();
        }
        read_all(&m);
        assert_eq!(stub.reads(), (5, 3, 3));
        // a handle of a handle forgets as well, also when its order fails
        stub.fail_orders.set(true);
        {
            let sys = m.system().unwrap();
            let inner = sys.clerk().unwrap();
            assert!(inner.order(&json!([])).is_err());
        }
        read_all(&m);
        assert_eq!(stub.reads(), (6, 4, 4));
        assert_eq!(stub.orders.get(), 3);
    }

    #[test]
    fn the_seat_holders_are_remembered_until_an_order() {
        let stub = Stub::default();
        let h = Handle(&stub);
        let m = Memo::new(&h);
        let first = m.seat_holders("r").unwrap();
        assert_eq!(m.seat_holders("r").unwrap(), first);
        assert_eq!(stub.seats.get(), 1);
        // another room is a read of its own
        m.seat_holders("q").unwrap();
        assert_eq!(stub.seats.get(), 2);
        // an order through the memo forgets them
        m.order(&json!([])).unwrap();
        assert_ne!(m.seat_holders("r").unwrap(), first);
        assert_eq!(stub.seats.get(), 3);
        // so does one through a carrier handle, which reads without remembering
        {
            let sys = m.system().unwrap();
            sys.seat_holders("r").unwrap();
            sys.order(&json!([])).unwrap();
        }
        m.seat_holders("r").unwrap();
        m.seat_holders("r").unwrap();
        assert_eq!(stub.seats.get(), 5);
    }

    #[test]
    fn a_failed_read_is_not_remembered() {
        let stub = Stub::default();
        let h = Handle(&stub);
        let m = Memo::new(&h);
        stub.fail_reads.set(true);
        assert!(m.get("a").is_err());
        assert!(m.ends("a", "room", 0, 1).is_err());
        assert!(m.rooms().is_err());
        assert!(m.get("a").is_err());
        assert!(m.ends("a", "room", 0, 1).is_err());
        assert!(m.rooms().is_err());
        assert_eq!(stub.reads(), (2, 2, 2));
        stub.fail_reads.set(false);
        read_all(&m);
        assert_eq!(stub.reads(), (3, 3, 3));
        read_all(&m);
        assert_eq!(stub.reads(), (3, 3, 3));
    }
}
