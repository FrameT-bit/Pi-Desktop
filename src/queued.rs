//! Recover Pi queues only at an authoritative idle boundary. `agent_end` alone
//! is not idle: the backend may still consume follow-ups in its post-run loop.
use std::collections::{HashMap, VecDeque};
use serde_json::{json, Value};

#[derive(Default)]
pub struct Pump {
    running: bool,
    idle_known: bool,
    may_be_idle: bool,
    remote: usize,
    remote_revision: u64,
    clear_revision: u64,
    pending: VecDeque<String>,
    clearing: Option<String>,
    sending: Option<(String, String)>,
    cancelled_clear: bool,
    blocked: bool,
    sequence: u64,
    manual_restore: HashMap<String, Vec<String>>,
}

#[derive(Default)]
pub struct Effect {
    pub commands: Vec<Value>,
    pub restored: Vec<String>,
    pub intercept: bool,
}

pub fn texts(data: &Value) -> Vec<String> {
    ["steering", "followUp"].into_iter().flat_map(|key|
        data.get(key).and_then(Value::as_array).into_iter().flatten()
            .filter_map(Value::as_str).filter(|text| !text.trim().is_empty()).map(str::to_string)
    ).collect()
}

impl Pump {
    pub fn count(&self) -> usize { self.remote + self.pending.len() }
    pub fn local_count(&self) -> usize { self.pending.len() }
    pub fn has_work(&self) -> bool {
        self.count() > 0 || self.clearing.is_some() || self.sending.is_some()
    }

    pub fn outgoing(&mut self, command: &Value) {
        match command["type"].as_str().unwrap_or("") {
            "prompt" => { self.running = true; self.may_be_idle = false; self.blocked = false; }
            "steer" | "follow_up" => { self.remote += 1; self.blocked = false; }
            "clear_queue" => {
                self.cancelled_clear = self.clearing.is_some();
                self.blocked = true;
                let local = self.pending.drain(..).collect();
                self.manual_restore.insert(command["id"].as_str().unwrap_or("").into(), local);
            }
            _ => {}
        }
    }

    pub fn record(&mut self, record: &Value) -> Effect {
        let mut effect = Effect::default();
        let id = record["id"].as_str().unwrap_or("");
        match record["type"].as_str().unwrap_or("") {
            "agent_start" => { self.running = true; self.idle_known = true; self.may_be_idle = false; }
            "agent_end" => self.may_be_idle = true,
            "agent_settled" => { self.running = false; self.idle_known = true; }
            "queue_update" => {
                self.remote = texts(record).len();
                self.remote_revision += 1;
            }
            "response" => {
                let success = record["success"].as_bool().unwrap_or(true);
                if self.clearing.as_deref() == Some(id) {
                    self.clearing = None;
                    effect.intercept = success;
                    if success {
                        if self.remote_revision == self.clear_revision { self.remote = 0; }
                        let cleared = texts(&record["data"]);
                        if self.cancelled_clear { effect.restored.extend(cleared); }
                        else { self.pending.extend(cleared); }
                    } else { self.blocked = true; }
                    self.cancelled_clear = false;
                } else if self.sending.as_ref().is_some_and(|(request, _)| request == id) {
                    let (_, text) = self.sending.take().unwrap();
                    if !success {
                        self.pending.push_front(text);
                        self.running = false;
                        self.blocked = true;
                    } else if record["data"]["disposition"] == "handled" {
                        self.running = false;
                    } else { self.running = true; }
                } else if id.starts_with("desktop-queue-") {
                    effect.intercept = true;
                } else if record["command"] == "clear_queue" {
                    if let Some(local) = self.manual_restore.remove(id) {
                        if success { effect.restored.extend(local); }
                        else { self.pending.extend(local); }
                    }
                } else if record["command"] == "get_state" {
                    if let Some(count) = record["data"].get("pendingMessageCount")
                        .or_else(|| record["data"].get("HangingMessageCount")).and_then(Value::as_u64) {
                        self.remote = count as usize;
                    }
                    if let Some(running) = record["data"].get("isStreaming")
                        .or_else(|| record["data"].get("IsStreaming")).and_then(Value::as_bool) {
                        // A prompt in preflight already owns the next run, even
                        // if an older get_state response still says idle.
                        if self.sending.is_none() && (running || !self.running || self.may_be_idle) {
                            self.running = running;
                        }
                        self.idle_known = true;
                    }
                } else if record["command"] == "prompt" && record["data"]["disposition"] == "handled" {
                    self.running = false;
                    self.idle_known = true;
                } else if record["command"] == "prompt" && !success {
                    self.running = false;
                    self.idle_known = true;
                    self.blocked = true;
                }
            }
            _ => {}
        }
        if !self.running && self.idle_known && !self.blocked && self.clearing.is_none() && self.sending.is_none() {
            self.sequence += 1;
            if self.remote > 0 {
                let id = format!("desktop-queue-clear-{}", self.sequence);
                self.clearing = Some(id.clone());
                self.clear_revision = self.remote_revision;
                effect.commands.push(json!({"id":id,"type":"clear_queue"}));
            } else if let Some(text) = self.pending.pop_front() {
                let id = format!("desktop-queue-prompt-{}", self.sequence);
                self.sending = Some((id.clone(), text.clone()));
                self.running = true;
                self.may_be_idle = false;
                effect.commands.push(json!({"id":id,"type":"prompt","message":text,"streamingBehavior":"followUp"}));
            }
        }
        effect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abort_and_finish_drain_fifo_without_duplicate_requests() {
        for aborted in [false, true] {
            let mut pump = Pump::default();
            pump.record(&json!({"type":"agent_start"}));
            assert!(pump.record(&json!({"type":"queue_update","followUp":["one","two"]})).commands.is_empty());
            assert!(pump.record(&json!({"type":"agent_end"})).commands.is_empty());
            let clear = pump.record(&json!({"type":"agent_settled","aborted":aborted})).commands.remove(0);
            assert!(pump.record(&json!({"type":"agent_settled"})).commands.is_empty());
            let first = pump.record(&json!({"type":"response","id":clear["id"],"command":"clear_queue","success":true,
                "data":{"steering":[],"followUp":["one","two"]}})).commands.remove(0);
            assert_eq!(first["message"], "one");
            assert!(pump.record(&json!({"type":"response","id":clear["id"],"command":"clear_queue","success":true,
                "data":{"followUp":["one","two"]}})).commands.is_empty());
            assert_eq!(pump.count(), 1);
            pump.record(&json!({"type":"response","id":first["id"],"command":"prompt","success":true,"data":{"disposition":"started"}}));
            let second = pump.record(&json!({"type":"agent_settled"})).commands.remove(0);
            assert_eq!(second["message"], "two");
        }
    }

    #[test]
    fn backend_auto_drain_never_resends_a_consumed_message() {
        let mut pump = Pump::default();
        pump.record(&json!({"type":"agent_start"}));
        pump.record(&json!({"type":"queue_update","followUp":["one"]}));
        pump.record(&json!({"type":"queue_update","followUp":[]}));
        assert!(pump.record(&json!({"type":"agent_settled"})).commands.is_empty());
    }

    #[test]
    fn failed_prompt_keeps_text_and_clear_restores_it() {
        let mut pump = Pump::default();
        pump.remote = 1;
        let clear = pump.record(&json!({"type":"agent_settled"})).commands.remove(0);
        let prompt = pump.record(&json!({"type":"response","id":clear["id"],"success":true,"data":{"followUp":["retry me"]}})).commands.remove(0);
        let failed = pump.record(&json!({"type":"response","id":prompt["id"],"success":false}));
        assert!(failed.commands.is_empty());
        assert_eq!(pump.count(), 1);
        pump.outgoing(&json!({"type":"clear_queue","id":"manual"}));
        let effect = pump.record(&json!({"type":"response","command":"clear_queue","id":"manual","success":true,"data":{}}));
        assert_eq!(effect.restored, ["retry me"]);
        assert_eq!(pump.count(), 0);
    }

    #[test]
    fn explicit_clear_cancels_an_inflight_automatic_drain() {
        let mut pump = Pump::default();
        pump.remote = 1;
        let clear = pump.record(&json!({"type":"agent_settled"})).commands.remove(0);
        pump.outgoing(&json!({"type":"clear_queue","id":"cancel"}));
        let effect = pump.record(&json!({"type":"response","id":clear["id"],"success":true,"data":{"followUp":["restore"]}}));
        assert!(effect.commands.is_empty());
        assert_eq!(effect.restored, ["restore"]);
    }

    #[test]
    fn stale_idle_state_cannot_start_two_prompts_during_preflight() {
        let mut pump = Pump::default();
        pump.remote = 1;
        let clear = pump.record(&json!({"type":"agent_settled"})).commands.remove(0);
        let prompt = pump.record(&json!({"type":"response","id":clear["id"],"success":true,
            "data":{"followUp":["one","two"]}})).commands.remove(0);
        assert!(pump.record(&json!({"type":"response","command":"get_state","data":{
            "isStreaming":false,"pendingMessageCount":0}})).commands.is_empty());
        assert!(pump.record(&json!({"type":"response","id":prompt["id"],"success":true,
            "command":"prompt","data":{"disposition":"started"}})).commands.is_empty());
        assert!(pump.running);
        assert!(pump.record(&json!({"type":"response","command":"get_state","data":{
            "isStreaming":false,"pendingMessageCount":0}})).commands.is_empty());
        assert!(pump.running);
    }

    #[test]
    fn new_input_during_a_clear_is_not_lost_or_sent_ahead_of_older_text() {
        let mut pump = Pump::default();
        pump.remote = 1;
        let first_clear = pump.record(&json!({"type":"agent_settled"})).commands.remove(0);
        pump.record(&json!({"type":"queue_update","followUp":[]}));
        pump.record(&json!({"type":"queue_update","followUp":["new"]}));
        let second_clear = pump.record(&json!({"type":"response","id":first_clear["id"],"success":true,
            "data":{"followUp":["old"]}})).commands.remove(0);
        assert_eq!(second_clear["type"], "clear_queue");
        let prompt = pump.record(&json!({"type":"response","id":second_clear["id"],"success":true,
            "data":{"followUp":["new"]}})).commands.remove(0);
        assert_eq!(prompt["message"], "old");
        assert_eq!(pump.pending.front().map(String::as_str), Some("new"));
    }
}
