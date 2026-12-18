use super::{deliver, lock, Duration, Instant, Value, REVISION};
use crate::{history::{Outcome, Record}, options::items};
use maapetit_maa::{CoreEvent, EventBus, MaaState, TaskStatus};
use tokio::sync::broadcast::{error::TryRecvError, Receiver};

fn enabled() -> Option<u16> {
    let guard = lock().ok()?;
    let settings = &guard.as_ref().ok()?.settings;
    (settings.enabled && settings.binding.is_some()).then_some(settings.minutes)
}

pub(crate) fn finished(record: &Record) -> Option<impl std::future::Future<Output = ()> + Send + 'static> {
    let revision = REVISION.subscribe();
    enabled()?;
    let message = result_message(record)?;
    Some(async move {
        if !revision.has_changed().unwrap_or(true) {
            let _ = deliver(message).await;
        }
    })
}

fn result_message(record: &Record) -> Option<String> {
    // EXPLORATION_INSTANCE_ID in client/src/types/exploration.ts. This background
    // run stops to yield the window before a regular task can start.
    if record.run.instance == "maapetit-exploration" {
        return None;
    }
    let title = match record.outcome {
        Outcome::Completed => "任务完成",
        Outcome::Stopped => "任务已停止",
        Outcome::Rejected if matches!(record.run.trigger, maapetit_maa::RunTrigger::Schedule) => "定时任务启动失败",
        Outcome::Rejected => "任务启动失败",
        Outcome::Failed => "任务执行失败",
        Outcome::Skipped => return None,
    };
    let done = record.tasks.iter().filter(|(_, s)| matches!(s, TaskStatus::Succeeded)).count();
    let elapsed = (record.finished_at - record.run.started_at).max(0) / 1000;
    Some(format!("MaaPetit · {title}\n成功 {done}/{} 项，耗时 {} 分 {} 秒",
        record.expected, elapsed / 60, elapsed % 60))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Trees, Coastal, Pond, Bridge }

impl Mode {
    fn plan(task: &Value, default: u16) -> Option<(Self, Duration)> {
        let (mode, prefix) = match task["taskName"].as_str()? {
            "tree_chopping" => (Self::Trees, None),
            "fishing_bazaar_bridge" => (Self::Bridge, None),
            "fishing_coastal" => (Self::Coastal, Some("CoastalFishing")),
            "fishing_inland_lake" => (Self::Pond, Some("InlandLakeFishing")),
            _ => return None,
        };
        let minutes = if let Some(prefix) = prefix {
            let options = &task["optionValues"];
            let toggle = &options[format!("{prefix}_IntervalNotify")];
            if toggle["value"] != true && toggle["caseName"] != "Yes" { return None; }
            let value = &options[format!("{prefix}_IntervalMinutes")]["values"]["minutes"];
            value.as_u64().or_else(|| value.as_str()?.parse().ok()).unwrap_or(30)
        } else { u64::from(default) };
        (1..=9999).contains(&minutes).then(|| (mode, Duration::from_secs(minutes * 60)))
    }

    async fn message(self, minutes: u64, run: &str, task: i64, trees: Option<u32>) -> String {
        let (label, journal) = match self {
            Self::Trees => ("自动砍树", ""),
            Self::Pond => ("鱼塘钓鱼", "inland_lake"),
            Self::Coastal => ("海岸钓鱼", "coastal"),
            Self::Bridge => ("桥上钓鱼", "bazaar_bridge"),
        };
        let mut text = format!("MaaPetit · {label}进行中\n已运行 {minutes} 分钟");
        if self == Self::Trees {
            if let Some(n) = trees { text.push_str(&format!("，已处理 {n} 个砍树点")); }
        } else if let Ok(stats) = maapetit_account::get_fishing_stats(None).await {
            if let Some([casts, catches, gold, escaped]) = fishing(&stats, journal, run, task) {
                text.push_str(&format!("\n抛竿 {casts} 次，钓获 {catches} 条，金色 {gold} 条，逃脱 {escaped} 次"));
            }
        }
        text
    }
}

// Only bounded scalar fields from the current session may enter a report.
fn fishing(stats: &Value, mode: &str, run: &str, task: i64) -> Option<[u64;4]> {
    items_by_day(stats)?.filter_map(|s| {
        if s["status"] != "running" || s["mode"] != mode { return None; }
        let time = chrono::DateTime::parse_from_rfc3339(s["started_at"].as_str()?).ok()?.timestamp();
        if s["meta"]["maa_run_id"] != run || s["meta"]["maa_task_id"] != task {
            return None;
        }
        let count = |k:&str| s[k].as_u64().filter(|n| *n < 10_000_000);
        Some((time, [count("casts")?,count("catches")?,count("gold_catches")?,count("escaped")?]))
    }).max_by_key(|(t,_)| *t).map(|(_,v)| v)
}

fn items_by_day(stats: &Value) -> Option<impl Iterator<Item=&Value>> {
    Some(stats["stats"]["days"].as_object()?.values().flat_map(|d| items(&d["sessions"])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn yielding_window_is_silent_but_real_task_stops_still_notify() {
        use crate::history::{Run, Trigger};
        let mut record = Run::new("maapetit-exploration", Trigger::Manual)
            .finish(Err(Outcome::Stopped));
        record.expected = 1;
        record.tasks = Box::new([(1, TaskStatus::Succeeded)]);
        record.finished_at = record.run.started_at + 38_000;
        assert_eq!(result_message(&record), None);

        record.run.instance = "daily".into();
        assert_eq!(
            result_message(&record).as_deref(),
            Some("MaaPetit · 任务已停止\n成功 1/1 项，耗时 0 分 38 秒")
        );
    }

    #[test]
    fn progress_is_task_scoped_and_never_forwards_account_fields() {
        let mut task = json!({"taskName":"fishing_inland_lake"});
        assert!(Mode::plan(&task,5).is_none());
        task["optionValues"] = json!({"InlandLakeFishing_IntervalNotify":{"value":true},
            "InlandLakeFishing_IntervalMinutes":{"values":{"minutes":"12"}}});
        assert_eq!(Mode::plan(&task,5).unwrap().1, Duration::from_secs(720));
        task["taskName"] = json!("tree_chopping");
        assert_eq!(Mode::plan(&task,5).unwrap().1, Duration::from_secs(300));
        let stats = json!({"stats":{"days":{"d":{"sessions":[{
            "mode":"inland_lake","status":"running","started_at":"2026-01-01T00:00:00Z",
            "meta":{"maa_run_id":"run","maa_task_id":42},
            "uid":"secret","log":"secret","casts":8,"catches":6,"gold_catches":1,"escaped":2
        }]}}}});
        assert_eq!(fishing(&stats,"inland_lake","run",42),Some([8,6,1,2]));
        assert_eq!(fishing(&stats,"inland_lake","other",42),None);
        assert_eq!(fishing(&stats,"coastal","run",42),None);
        assert_eq!(fishing(&stats,"inland_lake","run",41),None);
    }
}

pub(crate) struct Progress {
    rx: Option<Receiver<CoreEvent>>,
    active: Option<(String, Mode, Duration)>,
    since: Instant,
    due: Instant,
    check: Instant,
    trees: Option<u32>,
    sending: tokio::task::JoinSet<()>,
}

impl Progress {
    pub(crate) fn new(events: &EventBus) -> Self {
        let now = Instant::now();
        Self { rx: enabled().map(|_| events.subscribe()), active: None, since: now, due: now,
            check:now, trees:None, sending:tokio::task::JoinSet::new() }
    }

    pub(crate) fn tick(&mut self, id: &str, config: &maapetit_config::AppConfigState, maa: &MaaState, events: &EventBus, run: &str, group: &maapetit_maa::TaskGroup) {
        let now = Instant::now();
        if now < self.check { return; }
        self.check = now + Duration::from_secs(1);
        let Some(default) = enabled() else {
            self.rx = None;
            self.active = None;
            self.sending.abort_all();
            return;
        };
        let snapshot = config.snapshot();
        self.rx.get_or_insert_with(|| events.subscribe());
        let active = items(&snapshot.value["instances"]).iter().find(|v| v["id"] == id).and_then(|instance| {
            let state = maapetit_maa::get_instance_state(maa, id).ok()?;
            items(&instance["tasks"]).iter().find_map(|task| {
                let key = task["id"].as_str()?;
                if state.task_run_state.statuses.get(key)?.as_str() != "running" { return None; }
                let (mode, interval) = Mode::plan(task,default)?;
                Some((key.to_owned(),mode,interval))
            })
        });
        if active != self.active {
            self.sending.abort_all();
            self.trees = None;
            self.since = now;
            if let Some((_,_,interval)) = &active { self.due = now + *interval; }
            self.active = active;
        }
        let Some((ref key, mode, interval)) = self.active else { return; };
        if let Some(rx) = &mut self.rx {
            for _ in 0..512 {
                match rx.try_recv() {
                    Ok(CoreEvent::AgentOutput{instance_id,line,..}) if instance_id == id && mode == Mode::Trees => {
                        for raw in line.lines() {
                            if let Some(n) = raw.strip_prefix("MaaPetit:tree-points=")
                                .and_then(|s| s.parse::<u32>().ok()).filter(|n| *n < 1_000_000) {
                                self.trees = Some(n);
                            }
                        }
                    }
                    Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                    _ => {}
                }
            }
        }
        if now >= self.due {
            self.due = now + interval;
            while self.sending.try_join_next().is_some() {}
            if self.sending.is_empty() {
                let Some(task) = group.running_task_id(key) else { return; };
                let run = run.to_owned();
                let revision = REVISION.subscribe();
                let trees = self.trees;
                let minutes = self.since.elapsed().as_secs()/60;
                self.sending.spawn(async move {
                    let text = mode.message(minutes,&run,task,trees).await;
                    if !revision.has_changed().unwrap_or(true) { let _ = deliver(text).await; }
                });
            }
        }
    }
}
