//! The projects module's code as a WebAssembly component (world `i3cm:module`): dispatches
//! operations and hooks by name to `projects-logic`, with the kernel's connection as host.

wit_bindgen::generate!({ path: "../wit", world: "module" });

use projects_logic::Host;
use serde_json::Value;

struct Projects;

/// The kernel's connection, borrowed from the call or owned after `impersonate`.
enum Kernel<'a> {
    Call(&'a Connection),
    Carrier(Connection),
}

impl Kernel<'_> {
    fn conn(&self) -> &Connection {
        match self {
            Kernel::Call(c) => c,
            Kernel::Carrier(c) => c,
        }
    }
}

fn parse(text: Result<String, String>) -> Result<Value, String> {
    serde_json::from_str(&text?).map_err(|e| e.to_string())
}

impl Host for Kernel<'_> {
    fn me(&self) -> String {
        self.conn().me()
    }

    fn get(&self, id: &str) -> Result<Value, String> {
        parse(self.conn().get(id))
    }

    fn get_with(&self, id: &str, ends: &[&str]) -> Result<Value, String> {
        let options = serde_json::json!({ "ends": ends }).to_string();
        parse(self.conn().get_with(id, &options))
    }

    fn query(&self, t: &str, filter: &Value) -> Result<Value, String> {
        parse(self.conn().query(t, &filter.to_string()))
    }

    fn ends(&self, id: &str, end: &str, offset: u32, limit: u32) -> Result<Vec<String>, String> {
        let v = parse(self.conn().ends(id, end, offset, limit))?;
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default())
    }

    fn order(&self, ops: &Value) -> Result<Value, String> {
        parse(self.conn().order(&ops.to_string()))
    }

    fn rooms(&self) -> Result<Value, String> {
        parse(self.conn().rooms())
    }

    fn may(&self, id: &str, art: &str) -> Result<bool, String> {
        self.conn().may(id, art, None)
    }

    fn room_children(&self, room: &str, limit: u32, cursor: &str) -> Result<Value, String> {
        parse(self.conn().room_children(room, limit, cursor))
    }

    fn blockers(&self, ids: &[String]) -> Result<Value, String> {
        parse(self.conn().blockers(ids))
    }

    fn seat_holders(&self, room: &str) -> Result<Value, String> {
        parse(self.conn().seat_holders(room, None))
    }

    fn seats_of(&self, carrier: &str) -> Result<Value, String> {
        parse(self.conn().seats_of(carrier))
    }

    fn room_protection(&self, room: &str) -> Result<Value, String> {
        parse(self.conn().room_protection(room))
    }

    fn system(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Kernel::Carrier(
            self.conn().impersonate(projects_logic::CARRIER)?,
        )))
    }

    fn clerk(&self) -> Result<Box<dyn Host + '_>, String> {
        Ok(Box::new(Kernel::Carrier(
            self.conn().impersonate(projects_logic::CLERK)?,
        )))
    }
}

impl Guest for Projects {
    fn run(conn: &Connection, op: String, params: String) -> Result<String, String> {
        let params: Value = serde_json::from_str(&params).unwrap_or(Value::Null);
        projects_logic::dispatch(&Kernel::Call(conn), &op, &params).map(|v| v.to_string())
    }
}

export!(Projects);
