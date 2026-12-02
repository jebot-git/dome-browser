// SPDX-License-Identifier: GPL-3.0-or-later
//! Android embedder ownership for Dome's native Smallnet protocols.
use crate::{
    identities,
    smallnet::{Prompt, Smallnet},
};
use serde_json::{Value, json};
use servo::EventLoopWaker;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
};

const MAX_PENDING: usize = 32;
struct Pending {
    prompt: Prompt,
    owner: String,
    epoch: u64,
    save_fields: Vec<usize>,
}
struct PendingSave {
    id: String,
    owner: String,
}

pub(crate) struct Bridge {
    smallnet: Smallnet,
    session: String,
    epoch: u64,
    pending: BTreeMap<String, Pending>,
    saves: BTreeMap<PathBuf, PendingSave>,
}

impl Bridge {
    pub(crate) fn new(profile: &Path, waker: Box<dyn EventLoopWaker>) -> Self {
        let locations = identities::Locations {
            data: profile.join("smallnet-identities/data"),
            config: profile.join("smallnet-identities/config"),
        };
        let notifier: Arc<dyn Fn() + Send + Sync> = Arc::new(move || waker.wake());
        let smallnet = Smallnet::with_profile_options(
            Arc::new(AtomicBool::new(false)),
            profile,
            locations,
            notifier,
        );
        Self {
            smallnet,
            session: uuid::Uuid::new_v4().to_string(),
            epoch: 0,
            pending: BTreeMap::new(),
            saves: BTreeMap::new(),
        }
    }
    pub(crate) fn registry(&self) -> servo::protocol_handler::ProtocolRegistry {
        self.smallnet.registry()
    }

    /// Cancel unaccepted prompts before navigating. Accepted file saves retain
    /// their path/id mapping until the native writer reports its actual result.
    pub(crate) fn cancel_prompts(&mut self, mut emit: impl FnMut(&str, Value) -> bool) {
        self.epoch = self.epoch.wrapping_add(1);
        for (id, pending) in std::mem::take(&mut self.pending) {
            pending.prompt.respond(None);
            emit(&id, json!({"event":"cancel"}));
        }
    }
    pub(crate) fn poll(&mut self, owner: &str, mut emit: impl FnMut(&str, Value) -> bool) {
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, pending)| {
                pending.owner != owner || pending.epoch != self.epoch || pending.prompt.is_closed()
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            if let Some(pending) = self.pending.remove(&id) {
                pending.prompt.respond(None);
            }
            emit(&id, json!({"event":"cancel"}));
        }
        // An accepted transfer outlives foreground-tab/Activity changes. Its
        // original ID/path/owner mapping remains the authority for completion.
        let mut save_owners: BTreeSet<String> = self.saves.values().map(|save| save.owner.clone()).collect();
        save_owners.insert(owner.into());
        for save_owner in save_owners {
        while let Some(completed) = self.smallnet.next_completed_save(&save_owner) {
            if self.saves.get(&completed.path).is_some_and(|saved| saved.owner == completed.owner) {
                if let Some(saved) = self.saves.remove(&completed.path) {
                    emit(
                        &saved.id,
                        json!({"event":"save_complete","path":completed.path,"success":completed.success,"error":completed.error}),
                    );
                }
            }
        }
        }
        while self.pending.len() < MAX_PENDING {
            let Some(prompt) = self.smallnet.next_prompt(owner) else {
                break;
            };
            if prompt.is_closed() || !prompt.belongs_to(owner) {
                prompt.respond(None);
                continue;
            }
            let form = match &prompt.form {
                Some(text) => match serde_json::from_str::<Value>(text) {
                    Ok(form) if form.is_object() => Some(form),
                    _ => {
                        prompt.respond(None);
                        continue;
                    },
                },
                None => None,
            };
            let save_fields = form
                .as_ref()
                .and_then(|form| form["fields"].as_array())
                .map(|fields| {
                    fields
                        .iter()
                        .enumerate()
                        .filter(|(_, field)| field["kind"].as_str() == Some("save"))
                        .map(|(index, _)| index)
                        .collect()
                })
                .unwrap_or_default();
            let id = format!("{}:{}", self.session, uuid::Uuid::new_v4());
            let payload =
                json!({"event":"prompt","message":prompt.message,"form":form,"owner":owner});
            self.pending.insert(
                id.clone(),
                Pending {
                    prompt,
                    owner: owner.into(),
                    epoch: self.epoch,
                    save_fields,
                },
            );
            if !emit(&id, payload) {
                if let Some(pending) = self.pending.remove(&id) {
                    pending.prompt.respond(None);
                }
            }
        }
    }
    pub(crate) fn respond(
        &mut self,
        id: &str,
        answer: Option<String>,
        owner: &str,
        mut emit: impl FnMut(&str, Value) -> bool,
    ) -> bool {
        let Some(pending) = self.pending.remove(id) else {
            return false;
        };
        if pending.owner != owner
            || pending.epoch != self.epoch
            || pending.prompt.is_closed()
            || !pending.prompt.belongs_to(owner)
        {
            pending.prompt.respond(None);
            emit(id, json!({"event":"cancel"}));
            return false;
        }
        if let Some(text) = &answer {
            if text.len() > 8 * 1024 * 1024 {
                pending.prompt.respond(None);
                emit(id, json!({"event":"cancel"}));
                return false;
            }
            if !pending.save_fields.is_empty() {
                let paths = serde_json::from_str::<Vec<Value>>(text)
                    .ok()
                    .and_then(|fields| {
                        pending
                            .save_fields
                            .iter()
                            .map(|index| {
                                fields
                                    .get(*index)
                                    .and_then(|field| field["value"].as_str())
                                    .filter(|path| path.len() <= 4096)
                                    .map(PathBuf::from)
                                    .filter(|path| path.is_absolute())
                            })
                            .collect::<Option<Vec<_>>>()
                    });
                let Some(paths) = paths else {
                    pending.prompt.respond(None);
                    emit(id, json!({"event":"cancel"}));
                    return false;
                };
                if self.saves.len() + paths.len() > MAX_PENDING
                    || paths.iter().collect::<BTreeSet<_>>().len() != paths.len()
                    || paths.iter().any(|path| self.saves.contains_key(path))
                {
                    pending.prompt.respond(None);
                    emit(id, json!({"event":"cancel"}));
                    return false;
                }
                for path in paths {
                    self.saves.insert(
                        path,
                        PendingSave {
                            id: id.into(),
                            owner: owner.into(),
                        },
                    );
                }
            }
        }
        if answer.is_none() {
            emit(id, json!({"event":"cancel"}));
        }
        pending.prompt.respond(answer);
        true
    }
    pub(crate) fn next_notice(&self, owner: &str) -> Option<String> {
        self.smallnet.next_notice(owner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Clone)]
    struct Waker(Arc<AtomicUsize>);
    impl EventLoopWaker for Waker {
        fn clone_box(&self) -> Box<dyn EventLoopWaker> { Box::new(self.clone()) }
        fn wake(&self) { self.0.fetch_add(1, Ordering::SeqCst); }
    }
    fn fixture() -> (Bridge, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let profile = std::env::temp_dir().join(format!("dome-bridge-{}", uuid::Uuid::new_v4()));
        (Bridge::new(&profile, Box::new(Waker(wakes.clone()))), wakes)
    }
    fn next(bridge: &mut Bridge, owner: &str) -> (String, Value) {
        let mut events = Vec::new(); bridge.poll(owner, |id,payload| { events.push((id.into(),payload)); true });
        assert_eq!(events.len(), 1); events.pop().unwrap()
    }
    #[test]
    fn prompts_wake_idle_loop_and_bind_answers_to_owner_session_and_navigation() {
        let (mut bridge, wakes) = fixture();
        let mut response = bridge.smallnet.enqueue_prompt_for_test("view-a", None);
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        bridge.poll("view-b", |_,_| panic!("prompt leaked to another view"));
        let (id,event) = next(&mut bridge,"view-a"); assert_eq!(event["event"], "prompt"); assert_eq!(event["owner"], "view-a"); assert!(event["form"].is_null());
        let (mut other,_) = fixture(); assert!(!other.respond(&id, Some("wrong".into()),"view-a",|_,_|true));
        assert!(bridge.respond(&id,Some("answer".into()),"view-a",|_,_|true)); assert_eq!(response.try_recv().unwrap().as_deref(),Some("answer"));
        assert!(!bridge.respond(&id,Some("duplicate".into()),"view-a",|_,_|true));
        let mut response = bridge.smallnet.enqueue_prompt_for_test("view-a",None); let (id,_) = next(&mut bridge,"view-a");
        let mut events=Vec::new(); bridge.cancel_prompts(|id,event|{events.push((id.to_owned(),event));true});
        assert_eq!(response.try_recv().unwrap(),None); assert_eq!(events[0].0,id); assert_eq!(events[0].1["event"],"cancel");
        assert!(!bridge.respond(&id,Some("stale".into()),"view-a",|_,_|true));
        let mut response = bridge.smallnet.enqueue_prompt_for_test("view-a",None); let (id,_) = next(&mut bridge,"view-a");
        assert!(!bridge.respond(&id,Some("cross-owner".into()),"view-b",|_,_|true)); assert_eq!(response.try_recv().unwrap(),None);
    }
    #[test]
    fn unavailable_callback_and_closed_consumer_never_leave_a_prompt_waiting() {
        let (mut bridge,_) = fixture(); let mut response = bridge.smallnet.enqueue_prompt_for_test("view-a",None);
        bridge.poll("view-a",|_,_|false); assert_eq!(response.try_recv().unwrap(),None); assert!(bridge.pending.is_empty());
        let response = bridge.smallnet.enqueue_prompt_for_test("view-a",None); drop(response);
        bridge.poll("view-a",|_,_|panic!("closed prompt was delivered")); assert!(bridge.pending.is_empty());
    }
    #[test]
    fn typed_save_completion_preserves_original_id_exact_path_and_result() {
        let (mut bridge,wakes) = fixture();
        let form = json!({"fields":[{"kind":"preview"},{"kind":"save"}]}).to_string();
        let mut response = bridge.smallnet.enqueue_prompt_for_test("view-a",Some(form)); let (id,event)=next(&mut bridge,"view-a"); assert!(event["form"].is_object());
        let path = std::env::temp_dir().join(format!("dome-save-{}",uuid::Uuid::new_v4()));
        let answer=json!([{"value":"preview"},{"value":path}]).to_string(); assert!(bridge.respond(&id,Some(answer.clone()),"view-a",|_,_|true)); assert_eq!(response.try_recv().unwrap(),Some(answer));
        bridge.cancel_prompts(|_,_|true); // Accepted saves survive navigation.
        bridge.smallnet.complete_save_for_test("view-b",path.clone(),true); bridge.poll("view-b",|_,_|panic!("cross-owner save event")); assert_eq!(bridge.saves.len(),1);
        bridge.smallnet.complete_save_for_test("view-a",path.clone(),true); let (completed,event)=next(&mut bridge,"view-a");
        assert_eq!(completed,id); assert_eq!(event["event"],"save_complete"); assert_eq!(event["path"],json!(path)); assert_eq!(event["success"],true); assert!(bridge.saves.is_empty()); assert!(wakes.load(Ordering::SeqCst)>=3);
    }
    #[test]
    fn save_answers_reject_relative_paths_and_duplicate_owned_destinations() {
        let (mut bridge,_) = fixture();
        let form = Some(json!({"fields":[{"kind":"save"}]}).to_string());
        let mut response=bridge.smallnet.enqueue_prompt_for_test("view-a",form.clone()); let (id,_)=next(&mut bridge,"view-a");
        assert!(!bridge.respond(&id,Some(r#"[{"value":"relative"}]"#.into()),"view-a",|_,_|true)); assert_eq!(response.try_recv().unwrap(),None);
        let mut first=bridge.smallnet.enqueue_prompt_for_test("view-a",form.clone()); let (id,_)=next(&mut bridge,"view-a");
        let path=std::env::temp_dir().join(format!("dome-exclusive-{}",uuid::Uuid::new_v4())); let answer=json!([{"value":path}]).to_string();
        assert!(bridge.respond(&id,Some(answer.clone()),"view-a",|_,_|true)); assert!(first.try_recv().unwrap().is_some());
        let mut second=bridge.smallnet.enqueue_prompt_for_test("view-a",form); let (id,_)=next(&mut bridge,"view-a");
        assert!(!bridge.respond(&id,Some(answer),"view-a",|_,_|true)); assert_eq!(second.try_recv().unwrap(),None);
    }
    #[test]
    fn accepted_save_completes_after_its_original_view_closes_or_loses_focus() {
        let (mut bridge,_) = fixture();
        let form=Some(json!({"fields":[{"kind":"save"}]}).to_string());
        let mut response=bridge.smallnet.enqueue_prompt_for_test("closed-view",form);
        let (id,_)=next(&mut bridge,"closed-view");
        let path=std::env::temp_dir().join(format!("dome-background-save-{}",uuid::Uuid::new_v4()));
        assert!(bridge.respond(&id,Some(json!([{"value":path}]).to_string()),"closed-view",|_,_|true));
        assert!(response.try_recv().unwrap().is_some());
        bridge.smallnet.complete_save_for_test("closed-view",path.clone(),false);
        // No current WebView is required to dispatch an already accepted save.
        let (completed,event)=next(&mut bridge, "");
        assert_eq!(completed,id); assert_eq!(event["event"],"save_complete"); assert_eq!(event["path"],json!(path)); assert_eq!(event["success"],false); assert!(bridge.saves.is_empty());
    }

}
