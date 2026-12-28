#!/usr/bin/env python3
"""
Export sub2api-z lifecycle profiles, lifetime usage output, and account-monitor
question bank / timelines into a credential-free `sentinel-migration-v1.json`
bundle that can be uploaded directly into CPR 哨兵 (cpr-sentinel).

Zero external Python dependencies: uses `psql` directly against your sub2api-z
PostgreSQL database (and optional account-monitor exported config JSON).

Example:
  python3 scripts/export_from_sub2api.py \
    --dsn "postgresql://sub2api:PASSWORD@127.0.0.1:5432/sub2api" \
    --out sentinel-migration-v1.json
"""
import argparse
import json
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path


def run_psql_json(dsn: str, sql: str):
    wrapped = f"SELECT COALESCE(json_agg(t), '[]'::json) FROM ({sql}) t;"
    proc = subprocess.run(
        ["psql", dsn, "-X", "-A", "-t", "-c", wrapped],
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"psql query failed: {proc.stderr.strip()}")
    raw = proc.stdout.strip()
    return json.loads(raw) if raw else []


def table_exists(dsn: str, table: str) -> bool:
    proc = subprocess.run(
        ["psql", dsn, "-X", "-A", "-t", "-c", f"SELECT to_regclass('public.{table}') IS NOT NULL;"],
        capture_output=True,
        text=True,
    )
    return proc.returncode == 0 and proc.stdout.strip().lower() == "t"


def to_ms(value):
    if value is None:
        return None
    if isinstance(value, (int, float)):
        return int(value * 1000) if value < 1e12 else int(value)
    text = str(value).strip()
    if not text:
        return None
    try:
        dt = datetime.fromisoformat(text.replace("Z", "+00:00"))
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=timezone.utc)
        return int(dt.timestamp() * 1000)
    except ValueError:
        return None


def convert_probe_cases(raw_tests):
    cases = []
    for item in raw_tests or []:
        if not isinstance(item, dict):
            continue
        cid = str(item.get("id") or "").strip()
        name = str(item.get("name") or "").strip()
        prompt = str(item.get("prompt") or "")
        expected = str(item.get("expected") or "")
        if not cid or not name or not prompt.strip() or not expected.strip():
            continue
        mode = str(item.get("match_mode") or "contains").lower()
        if mode not in ("number", "contains", "exact", "regex"):
            mode = "contains"
        role = "observe" if str(item.get("judge") or "").lower() == "observe" else "verdict"
        cases.append({
            "id": cid[:64],
            "name": name[:64],
            "enabled": bool(item.get("enabled", True)),
            "role": role,
            "prompt": prompt[:8192],
            "expected": expected[:1024],
            "matchMode": mode,
            "model": str(item.get("model") or "").strip(),
            "reasoningEffort": str(item.get("reasoning") or "").strip(),
        })
    return cases


def main():
    parser = argparse.ArgumentParser(description="Export sub2api-z + account-monitor data for cpr-sentinel")
    parser.add_argument("--dsn", required=True, help="PostgreSQL connection URL for sub2api-z")
    parser.add_argument("--monitor-config", type=Path, default=None, help="Optional account-monitor config JSON")
    parser.add_argument("--out", type=Path, default=Path("sentinel-migration-v1.json"), help="Output JSON path")
    args = parser.parse_args()

    # 1. Read OpenAI accounts (NO tokens/secrets exported!)
    accounts_rows = run_psql_json(
        args.dsn,
        """
        SELECT id, name, platform, type,
               credentials->>'email' AS email,
               credentials->>'chatgpt_account_id' AS upstream_account_id,
               credentials->>'plan_type' AS plan_type,
               credentials->>'subscription_expires_at' AS subscription_expires_at,
               created_at, deleted_at
        FROM accounts
        WHERE platform = 'openai'
        """,
    )
    by_id = {int(r["id"]): r for r in accounts_rows}

    # 2. Read lifecycle profiles if Z-05 table exists
    profiles_by_id = {}
    if table_exists(args.dsn, "account_lifecycle_profiles"):
        for r in run_psql_json(
            args.dsn,
            """
            SELECT account_id, account_name, account_email, plan_type, lifecycle_stage,
                   archive_reason, review_notes, source_batch, monthly_cost,
                   monthly_cost_currency, archived_at, created_at, external_meta
            FROM account_lifecycle_profiles
            WHERE platform = 'openai' OR platform = ''
            """,
        ):
            profiles_by_id[int(r["account_id"])] = r

    # 3. Aggregate historical lifetime output (USD, tokens, requests) per account
    stats_by_id = {}
    if table_exists(args.dsn, "account_lifecycle_daily_stats"):
        for r in run_psql_json(
            args.dsn,
            """
            SELECT account_id,
                   COALESCE(SUM(CASE WHEN account_cost > 0 THEN account_cost ELSE standard_cost END), 0)::float8 AS total_usd,
                   COALESCE(SUM(total_tokens), 0)::bigint AS total_tokens,
                   COALESCE(SUM(success_requests), 0)::bigint AS total_requests
            FROM account_lifecycle_daily_stats
            GROUP BY account_id
            """,
        ):
            stats_by_id[int(r["account_id"])] = r
    elif table_exists(args.dsn, "usage_logs"):
        for r in run_psql_json(
            args.dsn,
            """
            SELECT account_id,
                   COALESCE(SUM(total_cost), 0)::float8 AS total_usd,
                   COALESCE(SUM(input_tokens + output_tokens + cache_creation_tokens + cache_read_tokens), 0)::bigint AS total_tokens,
                   COUNT(*)::bigint AS total_requests
            FROM usage_logs
            GROUP BY account_id
            """,
        ):
            stats_by_id[int(r["account_id"])] = r

    # 4. Extract question bank from optional file or builtin_account_monitor if plaintext JSON
    probe_cases = []
    if args.monitor_config and args.monitor_config.is_file():
        cfg_data = json.loads(args.monitor_config.read_text(encoding="utf-8"))
        probe_cases = convert_probe_cases(cfg_data.get("tests") or cfg_data.get("config", {}).get("tests"))

    # 5. Merge all account IDs (active + archived/deleted)
    all_ids = sorted(set(by_id) | set(profiles_by_id))
    exported_accounts = []
    for aid in all_ids:
        a = by_id.get(aid, {})
        p = profiles_by_id.get(aid, {})
        s = stats_by_id.get(aid, {})
        meta = p.get("external_meta") if isinstance(p.get("external_meta"), dict) else {}

        plan_history = []
        for step in meta.get("plan_history") or []:
            if isinstance(step, dict) and step.get("plan"):
                plan_history.append({
                    "plan": str(step["plan"]).lower(),
                    "at": to_ms(step.get("at") or step.get("occurred_at")) or to_ms(p.get("created_at")) or 0,
                    "source": str(step.get("source") or "migrated"),
                    "note": str(step.get("note") or ""),
                })

        segments = []
        for seg in meta.get("degradation_timeline") or []:
            if isinstance(seg, dict) and seg.get("state") in ("normal", "degraded"):
                start = to_ms(seg.get("start"))
                last = to_ms(seg.get("last")) or start
                if start is not None:
                    segments.append({
                        "state": seg["state"],
                        "start": start,
                        "end": to_ms(seg.get("end")),
                        "last": last,
                        "rounds": int(seg.get("rounds") or 1),
                        "blips": int(seg.get("blips") or 0),
                    })

        is_archived = bool(a.get("deleted_at")) or p.get("lifecycle_stage") == "archived" or aid not in by_id
        exported_accounts.append({
            "legacyId": str(aid),
            "upstreamAccountId": a.get("upstream_account_id") or None,
            "email": a.get("email") or p.get("account_email") or None,
            "accountName": a.get("name") or p.get("account_name") or f"account-{aid}",
            "currentPlan": a.get("plan_type") or p.get("plan_type") or None,
            "stage": "archived" if is_archived else "active",
            "archiveReason": p.get("archive_reason") or ("原系统已删除" if is_archived else ""),
            "sourceBatch": p.get("source_batch") or "",
            "notes": p.get("review_notes") or "",
            "monthlyCost": float(p["monthly_cost"]) if p.get("monthly_cost") is not None else None,
            "monthlyCostCurrency": p.get("monthly_cost_currency") or "CNY",
            "subscriptionExpiresAt": a.get("subscription_expires_at") or None,
            "subscriptionWillRenew": None,
            "firstSeenAt": to_ms(a.get("created_at") or p.get("created_at")),
            "archivedAt": to_ms(p.get("archived_at") or a.get("deleted_at")),
            "planHistory": plan_history,
            "segments": segments,
            "migratedUsd": round(float(s.get("total_usd") or 0.0), 4),
            "migratedTokens": int(s.get("total_tokens") or 0),
            "migratedRequests": int(s.get("total_requests") or 0),
            "timelineRuns": [],
            "bars": {},
            "barNames": {},
            "events": [],
        })

    bundle = {
        "format": "sentinel-migration-v1",
        "version": 1,
        "probeCases": probe_cases,
        "accounts": exported_accounts,
    }
    args.out.write_text(json.dumps(bundle, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"Exported {len(exported_accounts)} accounts and {len(probe_cases)} probe cases -> {args.out}")


if __name__ == "__main__":
    try:
        main()
    except Exception as exc:
        print(f"Error: {exc}", file=sys.stderr)
        sys.exit(1)
