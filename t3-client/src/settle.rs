use crate::{Client, Launch};
use anyhow::Result;
use serde_json::{Value, json};

impl Client {
    pub fn settle(&mut self, launch: &Launch) -> Result<bool> {
        let data = self.tool(
            "t3_thread_read",
            json!({"threadId":launch.thread_id,"limit":1,"maxCharsPerItem":600}),
        )?;
        if !can_settle(&data["thread"], launch) {
            return Ok(false);
        }
        self.organize(launch, "settle")?;
        Ok(true)
    }

    pub fn reopen(&mut self, launch: &Launch) -> Result<()> {
        self.organize(launch, "unsettle")
    }

    fn organize(&mut self, launch: &Launch, action: &str) -> Result<()> {
        self.call(
            "t3_thread_organize",
            json!({"threadId":launch.thread_id,"action":action}),
        )?;
        Ok(())
    }
}

// A user may have continued or pinned the conversation during reply retrieval.
fn can_settle(t: &Value, launch: &Launch) -> bool {
    t["threadId"] == launch.thread_id
        && t["latestRunId"] == launch.run_id
        && t["status"] == "completed"
        && t["activeRunId"].is_null()
        && t["pendingRequestCount"] == 0
        && t["pendingBackgroundTasks"]
            .as_array()
            .is_none_or(Vec::is_empty)
        && t["pendingQuestionRequestIds"]
            .as_array()
            .is_none_or(Vec::is_empty)
        && ![
            "archived",
            "snoozed",
            "pinned",
            "settled",
            "blockedOnThreadWait",
        ]
        .iter()
        .any(|k| t[*k] == true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protects_active_or_changed_threads() {
        let launch = Launch {
            thread_id: "t".into(),
            run_id: "r".into(),
            link: None,
        };
        let t =
            json!({"threadId":"t","status":"completed","latestRunId":"r","pendingRequestCount":0});
        assert!(can_settle(&t, &launch));
        for (k, v) in [
            ("threadId", json!("other")),
            ("latestRunId", json!("new")),
            ("status", json!("waiting")),
            ("activeRunId", json!("busy")),
            ("pendingBackgroundTasks", json!([{}])),
            ("pendingRequestCount", json!(1)),
            ("pinned", json!(true)),
            ("archived", json!(true)),
        ] {
            let mut changed = t.clone();
            changed[k] = v;
            assert!(!can_settle(&changed, &launch));
        }
    }
}
