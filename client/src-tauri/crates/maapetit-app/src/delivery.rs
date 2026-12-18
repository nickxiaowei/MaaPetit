//! Final reports are built from native task statuses, never from callback arrival order.
use crate::{
    history::{Outcome, Record},
    options::items,
    report::{ReportOutcome, RunReport},
};
use maapetit_config::AppConfigState;
use maapetit_maa::TaskStatus;
use serde_json::Value;

/// Read the existing desktop notification format without exposing its fields to browsers.
fn channel(
    value: &Value,
    project: Option<&str>,
) -> Option<maapetit_notification::NotificationConfig> {
    if value["type"] != "qqBot" || value["enabled"] == false {
        return None;
    }
    let opened = maapetit_config::notification(project.unwrap_or_default(), value).ok()?;
    serde_json::from_value(opened).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FishingMode {
    Coastal,
    InlandLake,
}

impl FishingMode {
    pub(super) fn interval(task: &Value) -> Option<(Self, std::time::Duration)> {
        let (mode, toggle, interval) = match task["taskName"].as_str()? {
            "fishing_coastal" => (
                Self::Coastal,
                "CoastalFishing_IntervalNotify",
                "CoastalFishing_IntervalMinutes",
            ),
            "fishing_inland_lake" => (
                Self::InlandLake,
                "InlandLakeFishing_IntervalNotify",
                "InlandLakeFishing_IntervalMinutes",
            ),
            _ => return None,
        };
        let options = &task["optionValues"];
        if options[toggle]["value"] != true {
            return None;
        }
        let minutes = options[interval]["values"]["minutes"]
            .as_str()
            .unwrap_or("30")
            .parse::<u64>()
            .ok()?;
        (1..=9999)
            .contains(&minutes)
            .then(|| (mode, std::time::Duration::from_secs(60 * minutes)))
    }

    fn journal(self) -> &'static str {
        match self {
            Self::Coastal => "coastal",
            Self::InlandLake => "inland_lake",
        }
    }
}

struct FishingEvidence {
    run: String,
    tasks: Vec<i64>,
}

#[derive(Clone, Copy)]
enum Report {
    Final(Outcome),
    Progress(FishingMode),
}

/// No paths, arguments, arbitrary user labels, or raw native errors in outbound reports.
pub(super) struct Summary {
    weixin: Option<String>,
    report: Option<RunReport>,
    result: Report,
    fishing: Option<FishingEvidence>,
}

impl From<&Record> for Summary {
    fn from(record: &Record) -> Self {
        let outcome = match record.outcome {
            Outcome::Completed => Some(ReportOutcome::Completed),
            Outcome::Failed => Some(ReportOutcome::Failed),
            Outcome::Stopped => Some(ReportOutcome::Stopped),
            Outcome::Rejected => Some(ReportOutcome::Rejected),
            Outcome::Skipped => None,
        };
        let report = outcome.filter(|_| record.run.instance != "maapetit-exploration").map(|outcome| {
            let mut succeeded = Vec::new();
            let mut failed = Vec::new();
            for (index, (_, status)) in record.tasks.iter().enumerate() {
                match status {
                    TaskStatus::Succeeded => succeeded.push(index + 1),
                    TaskStatus::Failed => failed.push(index + 1),
                    _ => (),
                }
            }
            RunReport::new(
                outcome,
                record.run.trigger,
                record.run.started_at,
                record.finished_at,
            )
            .with_jobs(record.expected, succeeded, failed)
        });
        Self {
            weixin: record.run.weixin.clone(),
            report,
            result: Report::Final(record.outcome),
            fishing: None,
        }
    }
}

impl Summary {
    /// A progress timer belongs to one running fishing task.
    pub(super) fn progress(
        mode: FishingMode,
        start: i64,
        run: &crate::history::Run,
        task: Option<i64>,
    ) -> Self {
        Self {
            report: Some(RunReport::new(
                match mode {
                    FishingMode::Coastal => ReportOutcome::Coastal,
                    FishingMode::InlandLake => ReportOutcome::InlandLake,
                },
                run.trigger,
                start,
                chrono::Utc::now().timestamp_millis(),
            )),
            weixin: run.weixin.clone(),
            result: Report::Progress(mode),
            fishing: task.map(|task| FishingEvidence {
                run: run.id().into(),
                tasks: vec![task],
            }),
        }
    }

    pub(super) fn final_fishing(&mut self, record: &Record, group: &maapetit_maa::TaskGroup) {
        if group.expected() != group.ids().len() {
            return;
        }
        let tasks = group.ids_for_entries(&[
            "MaaPetit_CoastalFishing",
            "MaaPetit_InlandLakeFishing",
            "MaaPetit_BazaarBridgeFishing",
        ]);
        self.fishing = tasks
            .filter(|tasks| !tasks.is_empty())
            .map(|tasks| FishingEvidence {
                run: record.run.id().into(),
                tasks,
            });
    }

    async fn fishing_stats(
        &self,
        root: &std::path::Path,
        delivery: &Value,
    ) -> Option<maapetit_account::FishingReportStats> {
        if delivery["includeFishingStats"] == false {
            return None;
        }
        let evidence = self.fishing.as_ref()?;
        let mode = match self.result {
            Report::Progress(mode) => Some(mode.journal()),
            Report::Final(_) => None,
        };
        maapetit_account::fishing_report_stats(root, &evidence.run, &evidence.tasks, mode).await
    }

    fn enabled(&self, delivery: &Value) -> bool {
        delivery["enable"] == true
            && match self.result {
                Report::Progress(_) => true,
                Report::Final(outcome) => delivery[outcome.preference()]
                    .as_bool()
                    .unwrap_or(!matches!(outcome, Outcome::Stopped)),
            }
    }

    pub(super) async fn send(self, config: &AppConfigState) {
        self.send_using(config, Self::fishing_stats).await;
    }

    async fn send_using(
        self,
        config: &AppConfigState,
        load: impl AsyncFnOnce(
            &Self,
            &std::path::Path,
            &Value,
        ) -> Option<maapetit_account::FishingReportStats>,
    ) {
        let Some(report) = self.report.as_ref() else {
            return;
        };
        let snapshot = config.snapshot();
        let notification = &snapshot.value["settings"]["externalNotification"];
        let delivery = &notification["delivery"];
        let project = config.loaded_project_name();
        let weixin = current_weixin(self.weixin.as_ref());
        let original = eligible_targets(notification, project);
        if !self.enabled(delivery) || (weixin.is_none() && original.is_empty()) {
            return;
        }
        let stats = load(&self, config.data(), delivery).await;

        let current = config.snapshot();
        let settings = &current.value["settings"];
        let notification = &settings["externalNotification"];
        let delivery = &notification["delivery"];
        if !self.enabled(delivery) || config.loaded_project_name() != project {
            return;
        }
        let targets = eligible_targets(notification, project)
            .into_iter()
            .filter(|target| original.contains(target))
            .collect::<Vec<_>>();
        let (title, body, qq_markdown) = report.render_delivery(
            &chrono::Local,
            settings["language"].as_str(),
            delivery["detailLevel"] != "compact",
            delivery["includeFishingStats"] != false,
            stats.as_ref(),
            targets.iter().any(uses_qq_markdown),
        );
        dispatch(
            targets.into_iter(),
            current_weixin(weixin.as_ref()),
            title,
            body,
            qq_markdown,
        )
        .await;
    }
}

pub(super) fn current_weixin(original: Option<&String>) -> Option<String> {
    maapetit_notification::weixin::automatic_recipient().filter(|id| Some(id) == original)
}

fn eligible_targets(
    notification: &Value,
    project: Option<&str>,
) -> Vec<maapetit_notification::NotificationConfig> {
    items(&notification["configs"])
        .iter()
        .filter_map(|raw| {
            let target = channel(raw, project)?;
            let present = |value: Option<&str>| value.is_some_and(|value| !value.trim().is_empty());
            let valid = match target.kind.as_str() {
                "qqBot" => {
                    present(target.app_id.as_deref())
                        && present(target.app_secret.as_deref())
                        && present(target.user_openid.as_deref())
                }
                _ => false,
            };
            valid.then_some(target)
        })
        .collect()
}

pub(super) async fn send(
    notification: &Value,
    project: Option<&str>,
    weixin: Option<String>,
    title: String,
    body: String,
) {
    dispatch(
        items(&notification["configs"])
            .iter()
            .filter_map(|item| channel(item, project))
            .filter(|target| target.kind != "clawbotLive"),
        weixin,
        title,
        body,
        None,
    )
    .await;
}

fn uses_qq_markdown(target: &maapetit_notification::NotificationConfig) -> bool {
    target.kind == "qqBot" && target.format.as_deref() == Some("markdown")
}

async fn dispatch(
    targets: impl Iterator<Item = maapetit_notification::NotificationConfig>,
    weixin: Option<String>,
    title: String,
    body: String,
    qq_markdown: Option<String>,
) {
    if !maapetit_notification::desktop::active() { return; }
    let channels = targets
        .map(|mut target| {
            if uses_qq_markdown(&target) {
                target.qq_markdown = Some(
                    qq_markdown
                        .clone()
                        .unwrap_or_else(|| maapetit_notification::report_markdown(&title, &body)),
                );
            }
            target
        })
        .chain(weixin.and_then(|id| {
            serde_json::from_value(serde_json::json!({"type":"clawbotLive", "id":id})).ok()
        }))
        .collect();
    for receipt in maapetit_notification::send_external_notifications(channels, title, body).await {
        if !receipt.success {
            log::warn!("Run report delivery failed for {}", receipt.kind);
        }
    }
}

#[derive(Default)]
struct Catches(std::collections::VecDeque<(String, String)>);

impl Catches {
    fn message(
        &mut self,
        settings: &Value,
        event: maapetit_maa::AgentEventPayload,
    ) -> Option<(String, String)> {
        let delivery = &settings["externalNotification"]["delivery"];
        let (radiant, new_entry) = event.catch_flags()?;
        let special_enabled = delivery["sendOnRadiantCatch"] != false;
        let radiant = radiant && special_enabled;
        let new_entry = new_entry && delivery["sendOnNewPondFish"].as_bool().unwrap_or(special_enabled);
        if delivery["enable"] != true || !(radiant || new_entry) {
            return None;
        }
        let key = (event.instance_id, event.event_id);
        if self.0.contains(&key) {
            return None;
        }
        if self.0.len() == 128 {
            self.0.pop_front();
        }
        self.0.push_back(key);
        let (special, discovery, fallback, coastal, pond) = match settings["language"].as_str() {
            Some("en-US") => ("Radiant Catch", "New fish entry", "Fish", "Coastal Patrol", "Pond Fishing"),
            Some("zh-TW") => ("煥彩魚獲", "新圖鑑", "魚獲", "海岸巡邏", "魚塘釣魚"),
            Some("ja-JP") => ("輝く魚獲", "図鑑に新規登録", "釣果", "海岸巡回", "池釣り"),
            Some("ko-KR") => ("빛나는 어획", "도감 신규 등록", "물고기", "해안 순찰", "연못 낚시"),
            _ => ("焕彩鱼获", "新图鉴", "渔获", "海岸巡逻", "鱼塘钓鱼"),
        };
        let place = if event.data.mode == "inland_lake" { pond } else { coastal };
        let title = if radiant && new_entry {
            format!("✨ {special} · {discovery} ✨")
        } else if new_entry {
            format!("📖 {discovery}")
        } else {
            format!("✨ {special} ✨")
        };
        // Never forward unrecognized OCR lines, IDs or Markdown controls.
        let fish = event
            .data
            .fish_name
            .as_deref()
            .map(str::trim)
            .filter(|s| {
                s.chars().any(char::is_alphabetic)
                    && s.chars().all(|c| c.is_alphabetic() || " -·".contains(c))
            })
            .unwrap_or(fallback);
        Some((title, format!("{fish} · {place}")))
    }
}

pub(super) async fn catch_alerts(
    config: &AppConfigState,
    events: &mut tokio::sync::broadcast::Receiver<maapetit_maa::AgentEventPayload>,
) {
    use tokio::sync::broadcast::error::RecvError;
    let mut catches = Catches::default();
    loop {
        let event = match events.recv().await {
            Ok(event) => event,
            Err(RecvError::Closed) => return,
            Err(RecvError::Lagged(count)) => {
                log::warn!("Missed {count} agent notifications");
                continue;
            }
        };
        let snapshot = config.snapshot();
        let settings = &snapshot.value["settings"];
        if let Some((title, body)) = catches.message(settings, event) {
            send(
                &settings["externalNotification"],
                config.loaded_project_name(),
                maapetit_notification::weixin::automatic_recipient(),
                title,
                body,
            )
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{Run, Trigger};
    use serde_json::json;

    #[test]
    fn pond_alerts_merge_badges_respect_switches_and_ignore_replays() {
        let mut alerts = Catches::default();
        let event = |id: &str, kind: &str, name: &str| maapetit_maa::AgentEventPayload {
            v: 1,
            event_id: id.into(),
            kind: kind.into(),
            occurred_at: "now".into(),
            instance_id: "one".into(),
            data: maapetit_maa::RadiantCatchData {
                mode: "inland_lake".into(),
                fish_name: Some(name.into()),
                cast_index: Some(7),
            },
        };
        let mut settings = json!({"externalNotification":{"delivery":{"enable":true}}});
        let both = event("a", "fishing.radiant_new_catch", "青鱼");
        assert_eq!(alerts.message(&settings, both.clone()),
            Some(("✨ 焕彩鱼获 · 新图鉴 ✨".into(), "青鱼 · 鱼塘钓鱼".into())));
        assert!(alerts.message(&settings, both).is_none());
        let new = event("b", "fishing.new_catch", "UID 123456789");
        settings["externalNotification"]["delivery"]["sendOnRadiantCatch"] = json!(false);
        assert!(alerts.message(&settings, new.clone()).is_none());
        settings["externalNotification"]["delivery"]["sendOnNewPondFish"] = json!(true);
        assert_eq!(alerts.message(&settings, new),
            Some(("📖 新图鉴".into(), "渔获 · 鱼塘钓鱼".into())));
        let special = event("c", "fishing.radiant_catch", "青鱼");
        assert!(alerts.message(&settings, special.clone()).is_none());
        settings["externalNotification"]["delivery"] =
            json!({"enable":true,"sendOnNewPondFish":false});
        assert_eq!(alerts.message(&settings, special).unwrap().0, "✨ 焕彩鱼获 ✨");
        assert!(alerts.message(&settings, event("d", "fishing.new_catch", "青鱼")).is_none());
        let mut coastal = event("e", "fishing.radiant_catch", "青鱼");
        coastal.data.mode = "coastal".into();
        assert_eq!(alerts.message(&settings, coastal.clone()).unwrap().1, "青鱼 · 海岸巡逻");
        settings["externalNotification"]["delivery"]["enable"] = json!(false);
        assert!(alerts.message(&settings, event("f", "fishing.radiant_new_catch", "青鱼")).is_none());
    }

    #[test]
    fn background_yield_is_silent_but_a_real_stop_is_reported() {
        let stopped = |instance| Run::new(instance, Trigger::Manual).finish(Err(Outcome::Stopped));
        assert!(Summary::from(&stopped("maapetit-exploration")).report.is_none());
        assert!(Summary::from(&stopped("daily")).report.is_some());
        assert!(channel(&json!({"type":"customWebhook","url":"https://example.invalid"}),None).is_none());
    }

    #[test]
    fn stopped_and_rejected_runs_use_distinct_preferences() {
        for outcome in [
            Outcome::Completed,
            Outcome::Stopped,
            Outcome::Failed,
            Outcome::Rejected,
        ] {
            let record = Run::new("one", Trigger::Manual).finish(Err(outcome));
            let report = Summary::from(&record);
            assert!(!report.enabled(&json!({"enable":false})));
            assert_eq!(report.enabled(&json!({"enable":true,"sendWhenComplete":false,"sendWhenError":false,"sendWhenStopped":true})),outcome==Outcome::Stopped);
            assert_eq!(
                report
                    .enabled(&json!({"enable":true,"sendWhenComplete":true,"sendWhenError":false})),
                outcome == Outcome::Completed
            );
            assert_eq!(
                report
                    .enabled(&json!({"enable":true,"sendWhenComplete":false,"sendWhenError":true})),
                matches!(outcome, Outcome::Failed | Outcome::Rejected)
            );
        }
    }

    #[tokio::test]
    async fn missing_evidence_and_disabled_statistics_leave_the_report_enabled() {
        let record = Run::new("one", Trigger::Manual).finish(Err(Outcome::Completed));
        let mut report = Summary::from(&record);
        let delivery = json!({"enable":true});
        assert!(report.enabled(&delivery));
        assert!(
            report
                .fishing_stats(std::path::Path::new(""), &delivery)
                .await
                .is_none()
        );
        report.fishing = Some(FishingEvidence {
            run: "test".into(),
            tasks: vec![41],
        });
        let delivery = json!({"enable":true,"includeFishingStats":false});
        assert!(report.enabled(&delivery));
        assert!(
            report
                .fishing_stats(std::path::Path::new(""), &delivery)
                .await
                .is_none()
        );
    }
}
