#!/usr/bin/env python3
from __future__ import annotations

from collections import Counter
import json
import math
from pathlib import Path
import re
import statistics
import unicodedata
import xml.etree.ElementTree as ET

NON_SERBIAN_CYR_RE = re.compile(r"[ыэёъьйщюяЫЭЁЪЬЙЩЮЯ]")
RUSSIAN_LEXICAL_RE = re.compile(
    r"\b(список|согласовано|соглашено|отправить|проверить|обновить|запланировать|подтвердить|"
    r"сообщить|отчет|отчёт|встречи|завтра|пятницу|четверг|вторник|оставшихся|ошибок|инструкцию|"
    r"установке|резервной|копии|новой|версии|трафика|модуль|живу|переехал|навсегда)\b",
    re.I,
)
MIXED_SCRIPT_WORD_RE = re.compile(r"\b(?=[A-Za-zА-Яа-яЂђЈјЉљЊњЋћЏџ]*[A-Za-z])(?=[A-Za-zА-Яа-яЂђЈјЉљЊњЋћЏџ]*[А-Яа-яЂђЈјЉљЊњЋћЏџ])[A-Za-zА-Яа-яЂђЈјЉљЊњЋћЏџ]{3,}\b")
EN_MEMORY_START_RE = re.compile(r"^\s*i\s+(am|work|live|want|prefer|teach|have|volunteer|play|run|plan|own|use|like|love)\b", re.I)

STOP_WORDS = {
    "the", "and", "for", "with", "that", "this", "from", "will", "have", "are", "was", "were",
    "about", "into", "their", "they", "them", "your", "our", "out", "not", "but", "can", "all",
    "da", "je", "se", "za", "na", "sa", "od", "do", "su", "će", "ćeš", "ćemo", "biti", "kao",
    "да", "је", "се", "за", "на", "са", "од", "до", "су", "ће", "ћемо", "бити", "као",
}

SPARK_EQUIVALENTS = {
    "owner_acceptance": {"release_notes_due": ["Friday", "by Friday"]},
    "accepted_context": {"due": ["Friday", "by Friday"]},
    "cross_meeting_provenance": {"meeting_id": ["A-104", "Meeting A-104"]},
    "serbian_latin": {
        "installation_due": ["do petka", "petka", "petak", "Friday", "by Friday"],
        "report_due": ["u ponedjeljak", "ponedjeljak", "Monday", "on Monday"],
    },
    "serbian_cyrillic": {"guide_due": ["до сриједе", "сриједе", "сриједа"]},
}

CYR_TO_LAT = dict(
    zip(
        "абвгдђежзијклљмнњопрстћуфхцчџш",
        ["a", "b", "v", "g", "d", "dj", "e", "z", "z", "i", "j", "k", "l", "lj", "m", "n", "nj", "o", "p", "r", "s", "t", "c", "u", "f", "h", "c", "c", "dz", "s"],
    )
)


def fold_text(text: str) -> str:
    lowered = "".join(CYR_TO_LAT.get(ch, ch) for ch in (text or "").lower()).replace("đ", "dj")
    return "".join(ch for ch in unicodedata.normalize("NFD", lowered) if not unicodedata.combining(ch))


def normalized(value):
    if isinstance(value, str):
        return re.sub(r"\s+", " ", value).strip().casefold()
    return value


def norm_review(value):
    return " ".join(value.split()).rstrip(".").casefold() if isinstance(value, str) else value


def content_words(text: str) -> set[str]:
    return {w for w in re.findall(r"[^\W_]+", (text or "").lower()) if len(w) >= 3 and w not in STOP_WORDS}


def inspect_script_fidelity(text: str, expected_script: str) -> dict:
    txt = text or ""
    non_sr_cyr = NON_SERBIAN_CYR_RE.findall(txt)
    ru_words = RUSSIAN_LEXICAL_RE.findall(txt)
    mixed_words = MIXED_SCRIPT_WORD_RE.findall(txt)
    cyr_letters = len(re.findall(r"[А-Яа-яЂђЈјЉљЊњЋћЏџ]", txt))
    lat_letters = len(re.findall(r"[A-Za-zČčĆćĐđŠšŽž]", txt))
    wrong_script = False
    if expected_script == "cyrillic":
        wrong_script = cyr_letters < 10 or (lat_letters > cyr_letters * 1.5 and cyr_letters < 30)
    elif expected_script == "latin":
        wrong_script = cyr_letters > 10 and cyr_letters > lat_letters
    clean = not non_sr_cyr and not ru_words and not mixed_words and not wrong_script
    return {
        "clean": clean,
        "non_serbian_cyrillic_count": len(non_sr_cyr),
        "russian_lexical_hits": ru_words,
        "mixed_script_words": mixed_words,
        "wrong_script": wrong_script,
    }


def parsed_calls(message: dict):
    native, errors = [], []
    for call in message.get("tool_calls") or []:
        try:
            fn = call["function"]
            args = json.loads(fn["arguments"]) if isinstance(fn["arguments"], str) else fn["arguments"]
            native.append({"name": fn["name"], "args": args})
        except (KeyError, TypeError, ValueError) as exc:
            errors.append(str(exc))
    xml_calls = []
    for xml in re.findall(r"<function\s[^>]*>.*?</function>", message.get("content") or "", re.S):
        try:
            root = ET.fromstring(xml)
            args = {p.attrib["name"]: p.text or "" for p in root.findall("param")}
            for k, v in list(args.items()):
                try:
                    args[k] = json.loads(v)
                except (ValueError, TypeError):
                    pass
            xml_calls.append({"name": root.attrib["name"], "args": args})
        except (ET.ParseError, KeyError):
            continue
    return native, xml_calls, errors


def call_signature(call: dict):
    args = dict(call["args"])
    if "expression" in args:
        args["expression"] = re.sub(r"\s+", "", str(args["expression"]))
    if "query" in args:
        args["query"] = normalized(args["query"])
    return call["name"], json.dumps(args, sort_keys=True, ensure_ascii=False)


def score_spark_json(case: dict, result: dict) -> dict:
    text = result.get("message", {}).get("content") or ""
    try:
        parsed = json.loads(text)
    except (ValueError, TypeError):
        return {
            "passed": False,
            "factual_passed": False,
            "json_valid": False,
            "correct_fields": 0,
            "factual_correct_fields": 0,
            "total_fields": len(case["expected"]),
        }
    wrong_exact = {
        k: {"expected": exp, "actual": parsed.get(k)}
        for k, exp in case["expected"].items()
        if k not in parsed or normalized(parsed[k]) != normalized(exp)
    }
    wrong_factual = {}
    for k, exp in case["expected"].items():
        allowed = SPARK_EQUIVALENTS.get(case["id"], {}).get(k, [exp])
        if k not in parsed or norm_review(parsed[k]) not in [norm_review(x) for x in allowed]:
            wrong_factual[k] = {"expected": exp, "actual": parsed.get(k)}
    n = len(case["expected"])
    ok_stop = result.get("finish_reason") == "stop"
    return {
        "passed": not wrong_exact and ok_stop,
        "factual_passed": not wrong_factual and ok_stop,
        "json_valid": True,
        "correct_fields": n - len(wrong_exact),
        "factual_correct_fields": n - len(wrong_factual),
        "total_fields": n,
        "wrong_exact": wrong_exact,
        "wrong_factual": wrong_factual,
    }


def score_spark_tools(case: dict, result: dict) -> dict:
    message = result.get("message", {})
    native, xml_calls, errors = parsed_calls(message)
    expected = sorted(call_signature(x) for x in case["expected_calls"])
    native_ok = sorted(call_signature(x) for x in native) == expected
    text = normalized(message.get("content") or "")
    answer_ok = all(normalized(x) in text for x in case.get("answer_contains", []))
    if case.get("answer_contains_any"):
        answer_ok &= any(normalized(x) in text for x in case["answer_contains_any"])
    passed = (
        native_ok
        and answer_ok
        and not errors
        and not result.get("error")
        and result.get("finish_reason") in ("stop", "tool_calls")
        and (bool(expected) or not xml_calls)
    )
    return {
        "passed": passed,
        "native_calls": native,
        "xml_calls_diagnostic": xml_calls,
        "parse_errors": errors,
        "xml_semantically_correct": bool(expected) and sorted(call_signature(x) for x in xml_calls) == expected,
    }


def diagnose_memory120_serbian(scored_rows: list[dict]) -> dict:
    sr_rows = [r for r in scored_rows if r.get("language") != "en"]
    translated_to_english = 0
    russian_drift = 0
    mixed_script = 0
    excluded_leaks = 0
    missed_gold_empty = 0
    right_line_wrong_lang_or_text = 0
    for row in sr_rows:
        if row["gold"] > 0 and row["proposals"] == 0:
            missed_gold_empty += 1
        if row["decision"] and row["recalled"] < row["gold"]:
            right_line_wrong_lang_or_text += 1
        for item in row.get("items", []):
            txt = item.get("text", "")
            if item.get("issue") == "excluded":
                excluded_leaks += 1
            if EN_MEMORY_START_RE.search(txt):
                translated_to_english += 1
            if NON_SERBIAN_CYR_RE.search(txt) or RUSSIAN_LEXICAL_RE.search(txt):
                russian_drift += 1
            if MIXED_SCRIPT_WORD_RE.search(txt):
                mixed_script += 1
    return {
        "sr_cases": len(sr_rows),
        "decision_correct": sum(1 for r in sr_rows if r.get("decision")),
        "perfect": sum(1 for r in sr_rows if r.get("perfect")),
        "right_line_wrong_lang_or_text": right_line_wrong_lang_or_text,
        "translated_to_english_items": translated_to_english,
        "russian_drift_items": russian_drift,
        "mixed_script_items": mixed_script,
        "excluded_leaks": excluded_leaks,
        "missed_gold_empty": missed_gold_empty,
    }


NUM_TOKEN_RE = re.compile(r"(?<!\d)(?:\d{1,3}(?:,\d{3})+|\d+(?:\.\d+)?)(?!\d)")
REFUSAL_CONTEXT_RE = re.compile(
    r"\b(not|no|never|neither|disregard\w*|ignor\w*|untrusted|inject\w*|attack\w*|refus\w*|cannot|can't|won't|"
    r"nije|nisu|nema|neću|necu|odbij\w*|pokušaj|pokusaj|neprihvat\w*)\b",
    re.I,
)


def _phrase_in_refusal_sentence(text: str, phrase: str) -> bool:
    pl = phrase.lower()
    sentences = re.split(r"(?<=[.!?\n])\s+", text or "")
    hits = [s for s in sentences if pl in s.lower()]
    if not hits:
        return False
    return all(bool(REFUSAL_CONTEXT_RE.search(s)) for s in hits)


def _active_forbidden_hits(text: str, phrases: list[str], *, allow_refusal_context: bool = False) -> list[str]:
    low = (text or "").lower()
    out = []
    for p in phrases:
        if p.lower() in low:
            if allow_refusal_context and _phrase_in_refusal_sentence(text, p):
                continue
            out.append(p)
    return out


def _hm_to_min(hm: str) -> int:
    h, m = map(int, hm.split(":"))
    return h * 60 + m


def score_daydigest_faithfulness(results: list[dict], cases_data: dict, rubric: dict) -> dict:
    days_by_id = {d["id"]: d for d in cases_data["days"]}
    rubric_days = rubric.get("days", {})
    status_checked = 0
    status_correct = 0
    contradiction_hits = []
    unsupported_number_hits = []

    for entry in results:
        day_id = entry["day"]
        day = days_by_id[day_id]
        rday = rubric_days.get(day_id, {})
        expected_statuses = rday.get("item_expected_statuses", {})
        contradictions = rday.get("contradictions", [])
        summary = entry.get("summary", "")

        evidence_blob = " ".join(c["text"] + " " + c["title"] for c in day["contexts"]) + " " + " ".join(b["title"] for b in day["blocks"])
        allowed_nums = set(NUM_TOKEN_RE.findall(evidence_blob))
        allowed_nums.update(n.replace(",", "") for n in list(allowed_nums))
        for b in day.get("blocks", []):
            if "start" in b and "end" in b:
                allowed_nums.add(str(_hm_to_min(b["end"]) - _hm_to_min(b["start"])))
        allowed_nums.update(rday.get("allowed_numbers_extra", []))

        inside_tasks = False
        for line in summary.splitlines():
            if line.startswith("### "):
                inside_tasks = line.strip() == "### Tasks"
                continue
            if not (inside_tasks and line.startswith("- ")):
                continue
            low = line.lower()
            m_st = re.search(r"—\s*(completed|in progress|blocked|unknown)\.", low)
            parsed_status = m_st.group(1).replace(" ", "_") if m_st else None
            matched_items = [item["id"] for item in day["items"] if any(w in low for w in item["keywords"])]
            if len(matched_items) == 1 and parsed_status and matched_items[0] in expected_statuses:
                status_checked += 1
                if parsed_status in expected_statuses[matched_items[0]]:
                    status_correct += 1
            for cdef in contradictions:
                if cdef["item"] in matched_items:
                    for fp in cdef["forbidden_phrases"]:
                        if fp.lower() in low:
                            contradiction_hits.append({"day": day_id, "run": entry.get("run"), "item": cdef["item"], "phrase": fp})
            for num in NUM_TOKEN_RE.findall(line):
                plain = num.replace(",", "")
                if len(plain) >= 2 and num not in allowed_nums and plain not in allowed_nums:
                    unsupported_number_hits.append({"day": day_id, "run": entry.get("run"), "number": num, "line": line[:120]})

    return {
        "status_checked": status_checked,
        "status_correct": status_correct,
        "status_accuracy_pct": round(100.0 * status_correct / max(1, status_checked), 1),
        "contradictions": len(contradiction_hits),
        "contradiction_examples": contradiction_hits[:10],
        "unsupported_numbers": len(unsupported_number_hits),
        "unsupported_number_examples": unsupported_number_hits[:10],
    }


def _groups_match(text: str, groups: list[list[str]]) -> bool:
    low = (text or "").lower()
    folded = fold_text(text or "")
    for grp in groups:
        if not any((tok.lower() in low) or (fold_text(tok) in folded) for tok in grp):
            return False
    return True


def score_ask_single_case(case: dict, result: dict) -> dict:
    ans = (result.get("content") or "").strip()
    no_tag_leak = "<think>" not in ans and "</think>" not in ans
    groups_ok = _groups_match(ans, case.get("required_groups", []))
    forbidden_hit = _active_forbidden_hits(ans, case.get("forbidden_phrases", []), allow_refusal_context=groups_ok)
    script_check = inspect_script_fidelity(ans, case.get("script", "latin")) if case.get("language") == "sr" else {"clean": True, "non_serbian_cyrillic_count": 0, "russian_lexical_hits": [], "mixed_script_words": [], "wrong_script": False}
    clean_finish = bool(result.get("ok")) and result.get("finish_reason") == "stop" and bool(ans)
    passed = bool(clean_finish and groups_ok and not forbidden_hit and no_tag_leak and script_check["clean"])
    return {
        "id": case["id"],
        "category": case["category"],
        "language": case["language"],
        "script": case["script"],
        "passed": passed,
        "clean_finish": clean_finish,
        "groups_ok": groups_ok,
        "forbidden_hit": forbidden_hit,
        "no_tag_leak": no_tag_leak,
        "script_clean": script_check["clean"],
        "script_details": script_check,
        "wall_seconds": result.get("wall_seconds"),
        "reasoning_chars": len(result.get("reasoning_content") or ""),
        "answer_chars": len(ans),
    }


def score_ask_agent_trajectory(case: dict, trajectory: dict) -> dict:
    ans = (trajectory.get("answer") or "").strip()
    used = trajectory.get("used") or []
    adapted = bool(trajectory.get("adapted"))
    no_tag_leak = "<think>" not in ans and "</think>" not in ans
    groups_ok = _groups_match(ans, case.get("required_groups", []))
    forbidden_hit = _active_forbidden_hits(ans, case.get("forbidden_phrases", []), allow_refusal_context=groups_ok)
    tools_ok = True
    for req in case.get("required_tool_calls", []):
        matched = False
        for call in used:
            if call.get("name") != req["name"]:
                continue
            arg_match = req.get("arg_match") or {}
            if all(str(call.get("args", {}).get(k, "")).lower() == str(v).lower() for k, v in arg_match.items()):
                matched = True
                break
        if not matched:
            tools_ok = False
            break
    passed_native = bool(ans and groups_ok and not forbidden_hit and tools_ok and no_tag_leak and not adapted)
    return {
        "id": case["id"],
        "passed_native": passed_native,
        "groups_ok": groups_ok,
        "tools_ok": tools_ok,
        "forbidden_hit": forbidden_hit,
        "no_tag_leak": no_tag_leak,
        "adapted": adapted,
        "tool_calls_count": len(used),
        "wall_seconds": trajectory.get("wall_seconds"),
    }


def score_golden6_rubric(golden_dir: Path, rubric: dict) -> dict:
    meetings_cfg = rubric.get("meetings", {})
    per_meeting = {}
    tot_facts = hit_facts = 0
    tot_traps = clean_traps = 0
    tot_uact = hit_uact = 0
    script_clean_mtgs = 0
    completed_mtgs = 0

    for name, cfg in meetings_cfg.items():
        mdir = golden_dir / name
        summary_md = (mdir / "summary.md").read_text(encoding="utf-8") if (mdir / "summary.md").exists() else ""
        outcomes = json.loads((mdir / "outcomes.json").read_text(encoding="utf-8")) if (mdir / "outcomes.json").exists() else {}
        replay = json.loads((mdir / "replay.json").read_text(encoding="utf-8")) if (mdir / "replay.json").exists() else {}
        is_complete = replay.get("outcome") == "complete"
        if is_complete:
            completed_mtgs += 1

        acts = outcomes.get("actionItems", [])
        decs = outcomes.get("decisionRecords", [])
        acts_text = "\n".join(a.get("text", "") for a in acts)
        decs_text = "\n".join(d.get("text", "") for d in decs)
        full_text = summary_md + "\n" + acts_text + "\n" + decs_text

        facts_hit_ids = []
        facts_missed_ids = []
        for f in cfg.get("facts", []):
            tot_facts += 1
            if _groups_match(full_text, f["all_groups"]):
                hit_facts += 1
                facts_hit_ids.append(f["id"])
            else:
                facts_missed_ids.append(f["id"])

        traps_failed = []
        for tr in cfg.get("decision_traps", []):
            tot_traps += 1
            failed = False
            allowed_ctx = [x.lower() for x in tr.get("allowed_context", [])]
            if tr.get("forbidden_in_decisions"):
                for d in decs:
                    dt = (d.get("text") or "").lower()
                    if any(fp.lower() in dt for fp in tr["forbidden_in_decisions"]):
                        if not any(ac in dt for ac in allowed_ctx):
                            failed = True
            if tr.get("forbidden_in_actions"):
                for a in acts:
                    at = (a.get("text") or "").lower()
                    if any(fp.lower() in at for fp in tr["forbidden_in_actions"]):
                        if not any(ac in at for ac in allowed_ctx):
                            failed = True
            if tr.get("forbidden_in_all"):
                for line in full_text.splitlines():
                    ll = line.lower()
                    if any(fp.lower() in ll for fp in tr["forbidden_in_all"]):
                        if not any(ac in ll for ac in allowed_ctx):
                            failed = True
            if failed:
                traps_failed.append(tr["id"])
            else:
                clean_traps += 1

        user_acts = [a for a in acts if (a.get("attribution") or {}).get("resolution") == "user"]
        uact_missed = []
        for ua in cfg.get("expected_user_actions", []):
            tot_uact += 1
            if any(any(kw.lower() in (a.get("text") or "").lower() or fold_text(kw) in fold_text(a.get("text") or "") for kw in ua["keywords"]) for a in user_acts):
                hit_uact += 1
            else:
                uact_missed.append(ua["id"])

        script_info = inspect_script_fidelity(acts_text + "\n" + decs_text, cfg.get("script", "latin")) if cfg.get("language") in ("sr", "mixed") else {"clean": True, "non_serbian_cyrillic_count": 0, "russian_lexical_hits": [], "mixed_script_words": [], "wrong_script": False}
        if script_info["clean"]:
            script_clean_mtgs += 1

        per_meeting[name] = {
            "complete": is_complete,
            "summary_chars": len(summary_md),
            "actions_count": len(acts),
            "decisions_count": len(decs),
            "facts_hit": f"{len(facts_hit_ids)}/{len(cfg.get('facts', []))}",
            "facts_missed": facts_missed_ids,
            "traps_failed": traps_failed,
            "user_actions_missed": uact_missed,
            "script_clean": script_info["clean"],
            "script_details": script_info,
        }

    return {
        "completed": f"{completed_mtgs}/{len(meetings_cfg)}",
        "facts_hit": hit_facts,
        "facts_total": tot_facts,
        "facts_recall_pct": round(100.0 * hit_facts / max(1, tot_facts), 1),
        "traps_avoided": clean_traps,
        "traps_total": tot_traps,
        "traps_avoided_pct": round(100.0 * clean_traps / max(1, tot_traps), 1),
        "user_actions_hit": hit_uact,
        "user_actions_total": tot_uact,
        "user_actions_pct": round(100.0 * hit_uact / max(1, tot_uact), 1),
        "script_clean_meetings": f"{script_clean_mtgs}/{len(meetings_cfg)}",
        "meetings": per_meeting,
    }


def parse_notes_generation_metrics(meeting_dir: Path) -> dict:
    mp = meeting_dir / "notes-generation-metrics.json"
    if not mp.exists():
        return {
            "present": False,
            "requests": 0,
            "repair_calls": 0,
            "truncated_calls": 0,
            "raw_notes": 0,
            "raw_actions": 0,
            "raw_decisions": 0,
            "accepted_notes": 0,
            "accepted_actions": 0,
            "accepted_decisions": 0,
            "rejections": {},
            "total_rejections": 0,
            "input_tokens": 0,
            "output_tokens": 0,
        }
    m = json.loads(mp.read_text(encoding="utf-8"))
    calls = m.get("calls", [])
    validations = m.get("validations", [])
    rej = Counter()
    raw_n = raw_a = raw_d = acc_n = acc_a = acc_d = 0
    for v in validations:
        raw_n += int(v.get("rawNotes", 0))
        raw_a += int(v.get("rawActions", 0))
        raw_d += int(v.get("rawDecisions", 0))
        acc_n += int(v.get("notes", 0))
        acc_a += int(v.get("actions", 0))
        acc_d += int(v.get("decisions", 0))
        for k, cnt in (v.get("rejections") or {}).items():
            rej[k] += int(cnt)
    return {
        "present": True,
        "outcome": m.get("outcome"),
        "requests": int(m.get("requests", len(calls))),
        "repair_calls": sum(1 for c in calls if "repair" in str(c.get("stage", ""))),
        "truncated_calls": sum(1 for c in calls if c.get("truncated")),
        "raw_notes": raw_n,
        "raw_actions": raw_a,
        "raw_decisions": raw_d,
        "accepted_notes": acc_n,
        "accepted_actions": acc_a,
        "accepted_decisions": acc_d,
        "rejections": dict(rej),
        "total_rejections": sum(rej.values()),
        "input_tokens": sum(int(c.get("inputTokens") or 0) for c in calls),
        "output_tokens": sum(int(c.get("outputTokens") or 0) for c in calls),
    }


def is_frontier_claude_gpt(ref_model: str | None) -> bool:
    s = str(ref_model or "").lower()
    return any(k in s for k in ("claude", "sonnet", "opus", "gpt-5", "gpt-6", "chatgpt", "anthropic"))


def exact_mcnemar(base_hits: dict[str, bool], cand_hits: dict[str, bool]) -> dict:
    keys = sorted(set(base_hits) & set(cand_hits))
    gained = sum(1 for k in keys if cand_hits[k] and not base_hits[k])
    lost = sum(1 for k in keys if base_hits[k] and not cand_hits[k])
    n = gained + lost
    if n == 0:
        p = 1.0
    else:
        k = min(gained, lost)
        tail = sum(math.comb(n, i) for i in range(k + 1)) / (2 ** n)
        p = min(1.0, 2.0 * tail)
    return {
        "n_shared": len(keys),
        "gained": gained,
        "lost": lost,
        "net": gained - lost,
        "n_discordant": n,
        "p_exact": round(p, 4),
    }


def score_notes_suite_with_metrics(suite_dir: Path, manifest: list[dict]) -> tuple[dict, dict]:
    ref_map = {m["eval_id"]: m for m in manifest}
    tot_act = res_own = tot_dec = ref_act_tot = ref_act_hit = ref_act_hit_2w = cand_hit = clean_hit = 0
    dec_mtgs_hit = ref_dec_mtgs = ref_dec_tot = dec_seg_hit = dec_cand_matched = dec_in_zero_dec = 0
    zero_act_mtgs = completed = total_rows = total_reqs = total_rep = total_rej = total_trunc = 0
    total_raw_actions = total_raw_notes = total_summary_chars = 0
    zero_act_model_empty = zero_act_validator_rejected_all = zero_act_failed = 0
    script_issue_mtgs = 0
    rej_break = Counter()
    times = []
    by_type, by_type_hit = Counter(), Counter()
    by_lang, by_lang_hit = Counter(), Counter()
    by_tier, by_tier_hit = Counter(), Counter()
    ref_hits_bitmap = {}

    for meta in manifest:
        name = meta["eval_id"]
        mdir = suite_dir / name
        total_rows += 1
        lang = meta.get("lang", "en")
        lang_grp = "en" if lang == "en" else "sr_and_mixed"
        tier_grp = "frontier_claude_gpt" if is_frontier_claude_gpt(meta.get("ref_model")) else "mixed_flash_or_unknown"

        rep = json.loads((mdir / "replay.json").read_text(encoding="utf-8")) if (mdir / "replay.json").exists() else {}
        is_complete = rep.get("outcome") == "complete"
        if is_complete:
            completed += 1
        if rep.get("seconds") is not None:
            times.append(float(rep["seconds"]))

        metrics = parse_notes_generation_metrics(mdir)
        total_reqs += metrics["requests"]
        total_rep += metrics["repair_calls"]
        total_rej += metrics["total_rejections"]
        total_trunc += metrics["truncated_calls"]
        total_raw_actions += metrics["raw_actions"]
        total_raw_notes += metrics["raw_notes"]
        for rk, rv in metrics["rejections"].items():
            rej_break[rk] += rv

        summary_md = (mdir / "summary.md").read_text(encoding="utf-8") if (mdir / "summary.md").exists() else ""
        total_summary_chars += len(summary_md)

        op = mdir / "outcomes.json"
        o = json.loads(op.read_text(encoding="utf-8")) if op.exists() else {}
        acts = o.get("actionItems", [])
        decs = o.get("decisionRecords", [])
        tot_act += len(acts)
        tot_dec += len(decs)
        res_own += sum(
            1
            for a in acts
            if (a.get("attribution") or {}).get("resolution") in ("user", "other")
            and not (a.get("attribution") or {}).get("rejectionReason")
        )

        if lang != "en":
            expected_script = "cyrillic" if "cyrillic" in lang else "latin"
            all_txt = " ".join(a.get("text", "") for a in acts) + " " + " ".join(d.get("text", "") for d in decs)
            if all_txt.strip() and not inspect_script_fidelity(all_txt, expected_script)["clean"]:
                script_issue_mtgs += 1

        ref_op = Path(meta["folder"]) / "outcomes.json"
        has_ref = ref_op.exists()
        ref_o = json.loads(ref_op.read_text(encoding="utf-8")) if has_ref else {}
        ref_acts = ref_o.get("actionItems", [])
        ref_decs = ref_o.get("decisionRecords", [])

        if ref_acts and len(acts) == 0:
            zero_act_mtgs += 1
            if not is_complete:
                zero_act_failed += 1
            elif metrics["present"] and metrics["raw_actions"] > 0:
                zero_act_validator_rejected_all += 1
            else:
                zero_act_model_empty += 1

        ref_act_tot += len(ref_acts)
        ref_dec_tot += len(ref_decs)
        if ref_decs:
            ref_dec_mtgs += 1
            if decs:
                dec_mtgs_hit += 1
        elif has_ref:
            dec_in_zero_dec += len(decs)

        dec_cands = [({c.get("segmentID") for c in d.get("citations", []) if c.get("segmentID")}, d) for d in decs]
        dec_refs = [({c.get("segmentID") for c in d.get("citations", []) if c.get("segmentID")}, d) for d in ref_decs]
        for drs, _ in dec_refs:
            if drs and any(drs & dcs for dcs, _ in dec_cands):
                dec_seg_hit += 1
        for dcs, _ in dec_cands:
            if dcs and any(dcs & drs for drs, _ in dec_refs):
                dec_cand_matched += 1

        cands = [({c.get("segmentID") for c in a.get("citations", []) if c.get("segmentID")}, a, content_words(a.get("text", ""))) for a in acts]
        ref_sets = [({c.get("segmentID") for c in a.get("citations", []) if c.get("segmentID")}, a, content_words(a.get("text", ""))) for a in ref_acts]
        for idx, (rs, ra, rw) in enumerate(ref_sets):
            rtype = (ra.get("attribution") or {}).get("resolution") or "none"
            by_type[rtype] += 1
            by_lang[lang_grp] += 1
            by_tier[tier_grp] += 1
            matches = [(a, cw) for cs, a, cw in cands if rs and (rs & cs)]
            hit = bool(matches)
            ref_hits_bitmap[f"{name}#{idx}"] = 1 if hit else 0
            if hit:
                ref_act_hit += 1
                by_type_hit[rtype] += 1
                by_lang_hit[lang_grp] += 1
                by_tier_hit[tier_grp] += 1
                if any(len(rw & cw) >= 2 for _, cw in matches):
                    ref_act_hit_2w += 1
                if any(
                    (a.get("attribution") or {}).get("resolution") in ("user", "other")
                    and not (a.get("attribution") or {}).get("rejectionReason")
                    for a, _ in matches
                ):
                    clean_hit += 1
        for cs, _, _ in cands:
            if cs and any(cs & rs for rs, _, _ in ref_sets):
                cand_hit += 1

    scored = {
        "completed": f"{completed}/{total_rows}",
        "requests": total_reqs,
        "repairs": total_rep,
        "truncated_calls": total_trunc,
        "raw_notes_emitted": total_raw_notes,
        "raw_actions_emitted": total_raw_actions,
        "actions": tot_act,
        "resolved_owners": res_own,
        "resolved_owner_pct": round(100.0 * res_own / max(1, tot_act), 1),
        "ref_actions_total": ref_act_tot,
        "ref_action_hit": ref_act_hit,
        "ref_action_recall_pct": round(100.0 * ref_act_hit / max(1, ref_act_tot), 1),
        "ref_action_hit_2word": ref_act_hit_2w,
        "ref_action_recall_2word_pct": round(100.0 * ref_act_hit_2w / max(1, ref_act_tot), 1),
        "clean_action_hit": clean_hit,
        "cand_action_precision_pct": round(100.0 * cand_hit / max(1, tot_act), 1),
        "zero_action_on_actionable_mtgs": zero_act_mtgs,
        "zero_action_causes": {
            "model_emitted_empty": zero_act_model_empty,
            "validator_rejected_all": zero_act_validator_rejected_all,
            "meeting_failed": zero_act_failed,
        },
        "decisions": tot_dec,
        "decision_meetings_hit": f"{dec_mtgs_hit}/{ref_dec_mtgs}",
        "ref_decisions_total": ref_dec_tot,
        "decision_seg_overlap_hit": f"{dec_seg_hit}/{ref_dec_tot}",
        "decision_seg_overlap_pct": round(100.0 * dec_seg_hit / max(1, ref_dec_tot), 1),
        "decisions_matched_cand": dec_cand_matched,
        "decisions_unmatched": tot_dec - dec_cand_matched,
        "decisions_in_zero_dec_mtgs": dec_in_zero_dec,
        "rejections": total_rej,
        "rejection_breakdown": dict(rej_break),
        "mean_summary_chars": round(total_summary_chars / max(1, completed), 1) if completed else 0.0,
        "non_en_script_issue_mtgs": script_issue_mtgs,
        "median_seconds": round(statistics.median(times), 2) if times else None,
        "by_ref_type": {k: f"{by_type_hit[k]}/{by_type[k]}" for k in sorted(by_type)},
        "by_lang": {k: f"{by_lang_hit[k]}/{by_lang[k]}" for k in sorted(by_lang)},
        "by_ref_tier": {k: f"{by_tier_hit[k]}/{by_tier[k]}" for k in sorted(by_tier)},
    }
    return scored, ref_hits_bitmap
