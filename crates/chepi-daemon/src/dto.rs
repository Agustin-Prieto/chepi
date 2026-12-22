//! The JSON shapes the SPA parses (`ui/src/lib/types.ts`), mapped from
//! the core domain and the store's plain records. Collection fields are
//! always present; optional fields are `null` when absent.

use std::collections::HashMap;

use serde_json::{Value, json};

use chepi_core::domain::{Bot, BotStatus, Caterva, ConnectionKind, ProviderConnection, Usage};
use chepi_core::ids::BotId;
use chepi_store::repos::{AuditRecord, RunListing, UsageEntry, WorkRecord};

/// Unix seconds as an ISO-8601 UTC string (the SPA reads strings).
pub fn iso_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Howard Hinnant's `civil_from_days`: days since 1970-01-01 → date.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(m <= 2), m as u32, d as u32)
}

/// The UTC midnight window of the day `now_secs` falls in.
pub fn today_window(now_secs: u64) -> (u64, u64) {
    let start = now_secs - now_secs % 86_400;
    (start, start + 86_399)
}

/// A bot id from a name: lowercase ASCII slug; ids never leave
/// `[a-z0-9-]`, so they are safe anywhere an id is used.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            dash = false;
        } else if !out.is_empty() && !dash {
            out.push('-');
            dash = true;
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "bot".to_string()
    } else {
        out
    }
}

/// The provider half of a connection (the model picker groups by it).
pub fn provider_name(kind: &ConnectionKind) -> String {
    match kind {
        ConnectionKind::OpenRouter => "openrouter".to_string(),
        ConnectionKind::OpenAiCompatible { .. } => "openai_compatible".to_string(),
        ConnectionKind::Anthropic => "anthropic".to_string(),
        ConnectionKind::Unmapped(value) => value.clone(),
    }
}

fn status_str(status: BotStatus) -> &'static str {
    match status {
        BotStatus::Off => "off",
        BotStatus::Idle => "idle",
        BotStatus::Running => "running",
    }
}

/// The bot wire shape (`types.ts Bot`): `caterva_id` is derived from the
/// catervas' membership lists (bots do not store it), `status` is derived
/// from `enabled` plus running works, never stored (§7).
pub fn bot_json(bot: &Bot, caterva_id: &str, status: BotStatus) -> Value {
    let (provider, model) = match &bot.brain {
        Some(brain) => (json!(brain.connection.as_str()), json!(brain.model)),
        None => (Value::Null, Value::Null),
    };
    let (computer, workdir) = match &bot.computer {
        Some(chepi_core::domain::ComputerSpec::Local { path }) => {
            (json!("local"), json!(path.display().to_string()))
        }
        Some(chepi_core::domain::ComputerSpec::Container { .. }) => {
            (json!("container"), Value::Null)
        }
        Some(chepi_core::domain::ComputerSpec::Devbox { .. }) => (json!("devbox"), Value::Null),
        None => (Value::Null, Value::Null),
    };
    json!({
        "id": bot.id.as_str(),
        "name": bot.name,
        "caterva_id": caterva_id,
        "enabled": bot.enabled,
        "color": bot.color,
        "provider": provider,
        "model": model,
        "computer": computer,
        "workdir": workdir,
        "status": status_str(status),
    })
}

/// The caterva wire shape (`types.ts Caterva`).
pub fn caterva_json(caterva: &Caterva) -> Value {
    json!({ "id": caterva.id.as_str(), "name": caterva.name })
}

/// Which caterva each bot belongs to: the first caterva listing it.
pub fn caterva_membership(catervas: &[Caterva]) -> HashMap<BotId, String> {
    let mut map = HashMap::new();
    for caterva in catervas {
        for bot in &caterva.bot_ids {
            map.entry(bot.clone())
                .or_insert_with(|| caterva.id.as_str().to_string());
        }
    }
    map
}

/// The running-work wire shape (`types.ts RunningWork`). `started_at`
/// comes from the works row's `created_at`; `finished_at` is set once the
/// work is no longer running (its last `updated_at`).
pub fn work_record_json(record: &WorkRecord) -> Value {
    let status = match record.work.status {
        chepi_core::domain::WorkStatus::Running => "running",
        chepi_core::domain::WorkStatus::Done => "done",
        chepi_core::domain::WorkStatus::Failed => "failed",
    };
    let finished_at = match record.work.status {
        chepi_core::domain::WorkStatus::Running => Value::Null,
        _ => json!(iso_utc(record.updated_at_secs)),
    };
    json!({
        "id": record.work.id.as_str(),
        "bot_id": record.work.bot.as_str(),
        "status": status,
        "title": Value::Null,
        "started_at": iso_utc(record.created_at_secs),
        "finished_at": finished_at,
        "transcript": record.transcript,
        "transcript_lines": record.transcript_lines,
    })
}

pub fn work_status_str(status: chepi_core::domain::WorkStatus) -> &'static str {
    match status {
        chepi_core::domain::WorkStatus::Running => "running",
        chepi_core::domain::WorkStatus::Done => "done",
        chepi_core::domain::WorkStatus::Failed => "failed",
    }
}

/// The usage bucket (`types.ts UsageBucket`); cost in dollars as a float
/// (the store keeps millionths, no float money at rest).
pub fn usage_json(usage: &Usage) -> Value {
    json!({
        "cost": usage.cost_micros as f64 / 1_000_000.0,
        "tokens_in": usage.input_tokens,
        "tokens_out": usage.output_tokens,
    })
}

/// The `GET /api/usage` response (`types.ts UsageToday`): totals plus a
/// per-bot breakdown. `runs` counts agent runs (one per work, from the
/// `runs` table) — never model calls, which are the ledger rows.
pub fn usage_today_json(
    totals: &Usage,
    entries: &[UsageEntry],
    run_counts: &[(BotId, u64)],
    per_bot: bool,
) -> Value {
    let runs: u64 = run_counts.iter().map(|(_, count)| count).sum();
    let mut value = usage_json(totals);
    if let Some(object) = value.as_object_mut() {
        object.insert("runs".to_string(), json!(runs));
        if per_bot {
            // Tokens come from the ledger entries, run counts from the
            // runs table; a bot with runs but no usage rows (a model that
            // reported nothing) still gets its bucket.
            let mut buckets: HashMap<String, (Usage, u64)> = HashMap::new();
            for entry in entries {
                let slot = buckets
                    .entry(entry.bot.as_str().to_string())
                    .or_insert_with(|| (Usage::default(), 0));
                slot.0.input_tokens += entry.input_tokens;
                slot.0.output_tokens += entry.output_tokens;
                slot.0.cost_micros += entry.cost_micros;
            }
            for (bot, count) in run_counts {
                buckets
                    .entry(bot.as_str().to_string())
                    .or_insert_with(|| (Usage::default(), 0))
                    .1 += count;
            }
            let mut per_bot_value = serde_json::Map::new();
            for (bot, (usage, runs)) in buckets {
                let mut bucket = usage_json(&usage);
                bucket
                    .as_object_mut()
                    .unwrap()
                    .insert("runs".to_string(), json!(runs));
                per_bot_value.insert(bot, bucket);
            }
            object.insert("per_bot".to_string(), Value::Object(per_bot_value));
        }
    }
    value
}

/// The run wire shape (`GET /api/runs`, §9 S6): the run's ledger row with
/// bot, work, origin, model, tokens, cost, timestamps and the outcome
/// derived from the referenced work's status.
pub fn run_json(listing: &RunListing) -> Value {
    let run = &listing.run;
    let outcome = match listing.work_status {
        Some(chepi_core::domain::WorkStatus::Done) => "ok",
        Some(chepi_core::domain::WorkStatus::Failed) => "failed",
        Some(chepi_core::domain::WorkStatus::Running) => "running",
        None => {
            if run.finished_at_secs.is_some() {
                "ok"
            } else {
                "running"
            }
        }
    };
    json!({
        "id": run.id,
        "bot_id": run.bot.as_str(),
        "work_id": run.work.as_ref().map(chepi_core::ids::WorkId::as_str),
        "origin": run.origin,
        "model": run.model,
        "started_at": iso_utc(run.started_at_secs),
        "finished_at": run.finished_at_secs.map(iso_utc),
        "tokens_in": run.usage.input_tokens,
        "tokens_out": run.usage.output_tokens,
        "cost": run.usage.cost_micros as f64 / 1_000_000.0,
        "outcome": outcome,
    })
}

/// The open permission question wire shape (§9, v1.5 S1): the SPA
/// re-renders the paused card from it after a reload — shaped like the
/// `question` object of `question.created`. `command` is the tool call's
/// serialized input, `null` when the ask carried none.
pub fn question_json(record: &chepi_store::repos::QuestionRecord) -> Value {
    let question = &record.question;
    json!({
        "id": question.id.as_str(),
        "bot_id": question.bot.as_str(),
        "kind": question.tool,
        "title": question.prompt,
        "command": question.input,
    })
}

/// The routine wire shape (step 5): the SPA parses these keys defensively.
/// `last_run` is unix seconds, `null` when the routine never ran.
pub fn routine_json(routine: &chepi_core::routine::Routine) -> Value {
    json!({
        "id": routine.id.as_str(),
        "bot_id": routine.bot.as_str(),
        "label": routine.label,
        "enabled": routine.enabled,
        "every_secs": routine.every_secs,
        "last_run": routine.last_run,
    })
}

/// The connection wire shape (`types.ts Connection`): the shell kind is
/// `llm` for every provider connection; `models` lists the model ids the
/// registered bots pin on it (the model picker groups by connection).
pub fn connection_json(connection: &ProviderConnection, models: &[String]) -> Value {
    json!({
        "id": connection.id.as_str(),
        "name": connection.label,
        "kind": "llm",
        "provider": provider_name(&connection.kind),
        "models": models,
    })
}

/// The audit wire shape.
pub fn audit_json(record: &AuditRecord) -> Value {
    let outcome = match record.outcome {
        chepi_core::domain::AuditOutcome::Ok => "ok",
        chepi_core::domain::AuditOutcome::Error => "error",
    };
    json!({
        "id": record.id,
        "at": iso_utc(record.at_secs),
        "bot": record.bot.as_str(),
        "what": record.what,
        "computer": record.computer,
        "outcome": outcome,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_utc_formats_a_stable_utc_stamp() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        // 2025-11-05 12:34:56 UTC
        assert_eq!(iso_utc(1_762_346_096), "2025-11-05T12:34:56Z");
        // Leap-year day boundary.
        assert_eq!(iso_utc(1_709_251_200), "2024-03-01T00:00:00Z");
    }

    #[test]
    fn today_window_starts_at_utc_midnight() {
        let (from, to) = today_window(1_762_346_096);
        assert_eq!(from, 1_762_300_800); // 2025-11-05T00:00:00Z
        assert_eq!(to, 1_762_387_199);
    }

    #[test]
    fn slug_is_lowercase_ascii_and_never_empty() {
        assert_eq!(slug("Engineer"), "engineer");
        assert_eq!(slug("Miñor Bot!"), "mi-or-bot");
        assert_eq!(slug("///"), "bot");
    }
}
