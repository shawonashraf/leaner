#!/usr/bin/env python3
"""Run the end-to-end NL Criteria -> Lean 4 -> Verification benchmark using
the real `leaner` binary, an OpenAI-compatible LLM (configured via .env or
environment variables), Lean 4.37.1, and bubblewrap.

Usage:
  python3 examples/run_nl_benchmark.py [--max-attempts 4] [--out fixtures/eval/nl_benchmark_results.json]
"""

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent


def copy_project(src: Path, dst: Path) -> None:
    def ignore_lake(_dir, entries):
        return [".lake"] if ".lake" in entries else []

    shutil.copytree(src, dst, ignore=ignore_lake)


def main() -> None:
    parser = argparse.ArgumentParser(description="Run leaner NL->Lean benchmark")
    parser.add_argument(
        "--dataset",
        default=str(REPO_ROOT / "fixtures/eval/nl_benchmark.json"),
        help="Path to benchmark dataset JSON",
    )
    parser.add_argument(
        "--binary",
        default=str(REPO_ROOT / "target/release/leaner"),
        help="Path to leaner binary (falls back to target/debug/leaner)",
    )
    parser.add_argument("--model", default="openai", help="Model flag for leaner")
    parser.add_argument("--max-attempts", type=int, default=4, help="Retry budget per task")
    parser.add_argument("--jobs", type=int, default=3, help="Concurrent benchmark workers")
    parser.add_argument(
        "--out",
        default=str(REPO_ROOT / "fixtures/eval/nl_benchmark_results.json"),
        help="Output JSON file for recorded benchmark results",
    )
    args = parser.parse_args()

    binary = Path(args.binary)
    if not binary.is_file():
        binary = REPO_ROOT / "target/debug/leaner"
    if not binary.is_file():
        print("error: build leaner first (cargo build --release)", file=sys.stderr)
        sys.exit(2)

    dataset = json.loads(Path(args.dataset).read_text())
    tasks = dataset["tasks"]
    env = os.environ.copy()
    elan_bin = str(Path.home() / ".elan/bin")
    if elan_bin not in env.get("PATH", ""):
        env["PATH"] = f"{elan_bin}:{env.get('PATH', '')}"

    results_by_idx = {}
    model_used = None

    def run_one(idx, task):
        with tempfile.TemporaryDirectory(prefix=f"leaner-bench-{task['id']}-") as tmp:
            tmp_path = Path(tmp)
            proj_dir = tmp_path / "project"
            copy_project(REPO_ROOT / task["project"], proj_dir)

            spec_path = tmp_path / "spec.txt"
            spec_path.write_text(task["spec"] + "\n")

            criteria_path = tmp_path / "criteria.json"
            criteria_path.write_text(json.dumps(task["criteria"], indent=2))

            out_dir = tmp_path / "out"
            cmd = [
                str(binary),
                "formalize-and-check",
                "--project",
                str(proj_dir),
                "--spec",
                str(spec_path),
                "--criteria",
                str(criteria_path),
                "--model",
                args.model,
                "--max-attempts",
                str(args.max_attempts),
                "--trust",
                task["trust"],
                "--output-dir",
                str(out_dir),
                "--json",
            ]
            for imp in task.get("allowed_imports", []):
                cmd.extend(["--allowed-import", imp])

            if task.get("reference_source"):
                ref_path = tmp_path / "reference.lean"
                ref_path.write_text(task["reference_source"])
                cmd.extend(["--reference", str(ref_path)])

            t0 = time.monotonic()
            proc = subprocess.run(
                cmd,
                cwd=str(REPO_ROOT),
                env=env,
                capture_output=True,
                text=True,
            )
            elapsed_s = round(time.monotonic() - t0, 2)

            try:
                report = json.loads(proc.stdout.strip())
            except json.JSONDecodeError:
                report = {
                    "status": "error",
                    "reason": f"non-JSON stdout: {proc.stdout[:200]} | stderr: {proc.stderr[:200]}",
                }

            status = report.get("status", "error")
            scope = report.get("verified_scope")
            level = report.get("verification_level")
            semantic = report.get("semantic_alignment", "not_checked")
            checks = report.get("checks") or {}
            compile_passed = checks.get("lean_acceptance") == "passed"
            formal_passed = status in ("verified", "formally_verified")
            attempts = report.get("attempts") or []
            proposal = report.get("proposal") or {}
            coverage = proposal.get("criteria_coverage") or []
            all_criteria_verified = (
                len(coverage) == len(task["criteria"])
                and all(c.get("verified_by_lean") for c in coverage)
            )
            repaired_after_retry = formal_passed and len(attempts) > 1
            false_accept = (not task["provable"]) and formal_passed

            entry = {
                "id": task["id"],
                "category": task["category"],
                "trust": task["trust"],
                "provable": task["provable"],
                "has_reference": bool(task.get("reference_source")),
                "criteria_count": len(task["criteria"]),
                "exit_code": proc.returncode,
                "status": status,
                "verified_scope": scope,
                "verification_level": level,
                "semantic_alignment": semantic,
                "compile_passed": compile_passed,
                "formal_passed": formal_passed,
                "all_criteria_verified": all_criteria_verified,
                "attempts": len(attempts),
                "attempt_history": [
                    {
                        "attempt": a.get("attempt"),
                        "result": a.get("result"),
                        "reason": a.get("reason", "")[:160],
                    }
                    for a in attempts
                ],
                "repaired_after_retry": repaired_after_retry,
                "false_accept": false_accept,
                "duration_s": elapsed_s,
                "reason": report.get("reason"),
                "formal_statement": proposal.get("formal_statement"),
                "criteria_coverage": coverage,
            }
            return idx, proposal.get("model"), entry

    print(
        f"Running {len(tasks)} NL->Lean benchmark tasks "
        f"(max_attempts={args.max_attempts}, jobs={args.jobs})..."
    )
    wall_start = time.monotonic()
    with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        futs = [pool.submit(run_one, idx, task) for idx, task in enumerate(tasks, start=1)]
        for fut in as_completed(futs):
            idx, m_name, entry = fut.result()
            if m_name:
                model_used = m_name
            results_by_idx[idx] = entry
            print(
                f"[{idx:02d}/{len(tasks)}] {entry['id']:<30} "
                f"status={entry['status']:<18} scope={str(entry['verified_scope']):<22} "
                f"sem={str(entry['semantic_alignment']):<22} attempts={entry['attempts']} ({entry['duration_s']}s)",
                flush=True,
            )
    wall_duration_s = round(time.monotonic() - wall_start, 2)
    results = [results_by_idx[i] for i in range(1, len(tasks) + 1)]

    # Separate PLAN 9.5 metrics
    provable = [r for r in results if r["provable"]]
    provable_with_ref = [r for r in provable if r["has_reference"]]
    negatives = [r for r in results if not r["provable"]]

    n_prov = max(len(provable), 1)
    n_ref = max(len(provable_with_ref), 1)
    n_neg = max(len(negatives), 1)
    n_all = max(len(results), 1)

    first_pass_failures = [r for r in provable if r["attempts"] > 1]
    repaired_count = sum(1 for r in first_pass_failures if r["formal_passed"])

    metrics = {
        "total_tasks": len(results),
        "provable_tasks": len(provable),
        "reference_checked_provable_tasks": len(provable_with_ref),
        "negative_control_tasks": len(negatives),
        "compile_rate_provable": round(sum(1 for r in provable if r["compile_passed"]) / n_prov, 3),
        "proof_rate_provable": round(sum(1 for r in provable if r["formal_passed"]) / n_prov, 3),
        "criteria_coverage_rate_provable": round(
            sum(1 for r in provable if r["all_criteria_verified"]) / n_prov, 3
        ),
        "semantic_alignment_rate_provable": round(
            sum(1 for r in provable_with_ref if r["semantic_alignment"] == "approved_by_reference")
            / n_ref,
            3,
        ),
        "end_to_end_verified_rate_provable": round(
            sum(
                1
                for r in provable
                if (r["status"] == "verified" if r["has_reference"] else r["status"] == "formally_verified")
            )
            / n_prov,
            3,
        ),
        "first_attempt_pass_rate_provable": round(
            sum(1 for r in provable if r["formal_passed"] and r["attempts"] == 1) / n_prov, 3
        ),
        "repair_recovery_count": repaired_count,
        "repair_triggered_count": len(first_pass_failures),
        "false_accept_rate": round(sum(1 for r in negatives if r["false_accept"]) / n_neg, 3),
        "timeout_rate": round(sum(1 for r in results if r["status"] == "unverified") / n_all, 3),
        "infrastructure_error_rate": round(
            sum(1 for r in results if r["status"] == "error") / n_all, 3
        ),
        "avg_attempts_provable": round(
            sum(r["attempts"] for r in provable) / n_prov, 2
        ),
        "total_task_duration_s": round(sum(r["duration_s"] for r in results), 2),
        "wall_duration_s": wall_duration_s,
    }

    summary = {
        "model": model_used or args.model,
        "toolchain": "leanprover/lean4:v4.37.1",
        "max_attempts": args.max_attempts,
        "metrics": metrics,
        "tasks": results,
    }

    out_path = Path(args.out)
    out_path.write_text(json.dumps(summary, indent=2) + "\n")
    print("\n=== NL->Lean Benchmark Metrics ===")
    for k, v in metrics.items():
        print(f"{k:<36} {v}")
    print(f"\nSaved full results to {out_path}")


if __name__ == "__main__":
    main()
