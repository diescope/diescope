#!/usr/bin/env python3
"""Builds the local test data named in docs/features/site_navigation: the sets real and
synthetic, each a folder of report folders named by address, with a <set>.json of list
rows beside it whose submitter is null when the run is anonymous."""
import argparse, datetime, hashlib, json, random, re, shutil
from pathlib import Path

SETS = ("real", "synthetic")
SYNTHETIC_VERSION = "0.0.0-synthetic"
SYNTHETIC_RUNS = 5000
SYNTHETIC_WORKLOADS = 150

LOGINS = [
    "alice", "bob", "carol", "dmitri", "esi", "farah", "goran", "hiro", "ines", "jun",
    "kofi", "lena", "mateo", "noor", "oskar", "priya", "quinn", "rafa", "sana", "tomas",
    "uma", "vik", "wren", "xiu", "yara", "zeke", "amara", "bram", "chen", "dara",
    "emeka", "fynn", "gita", "hugo", "ivo", "jana", "kai", "luca", "mina", "nils",
]

# The real runs are on one GPU; these give the filters models and architectures to pick.
EXTRA_GPUS = [
    ("NVIDIA Tesla T4", "Turing", "TU104", "Turing"),
    ("NVIDIA L4", "Ada", "AD104", "Ada"),
    ("NVIDIA GeForce RTX 3090", "Ampere", "GA102", "Ampere"),
    ("NVIDIA A100 80GB PCIe", "Ampere", "GA100", "Ampere GA100"),
    ("NVIDIA GeForce RTX 4090", "Ada", "AD102", "Ada"),
    ("NVIDIA RTX 6000 Ada Generation", "Ada", "AD102", "Ada"),
    ("NVIDIA H100 80GB HBM3", "Hopper", "GH100", "Hopper"),
    ("NVIDIA H200", "Hopper", "GH100", "Hopper"),
    ("NVIDIA GeForce RTX 5080", "Blackwell", "GB203", "Blackwell"),
    ("NVIDIA GeForce RTX 5090", "Blackwell", "GB202", "Blackwell"),
]

COMMAND_FAMILIES = [
    "python3 train.py --model {model} --batch {batch} --precision {precision}",
    "python3 infer.py --model {model} --batch {batch}",
    "torchrun --nproc_per_node 1 finetune.py --config {config}.yaml",
    "llama-bench -m {gguf} -ngl 99 -p {prompt} -n {gen}",
    "burn {mode} {seconds}",
]

COMMAND_PARAMS = {
    "model": ["resnet50", "vit_b16", "bert-base", "llama-3-8b", "unet-sd15", "whisper-small"],
    "batch": ["16", "32", "64", "128", "256"],
    "precision": ["fp32", "fp16", "bf16"],
    "config": ["lora", "qlora", "full"],
    "gguf": ["Qwen2.5-7B-Instruct-Q4_K_M.gguf", "Llama-3.1-8B-Q8_0.gguf", "Mistral-7B-Q4_0.gguf"],
    "prompt": ["0", "512", "2048"],
    "gen": ["0", "128", "512"],
    "mode": ["fma", "int", "lds", "copy", "wmma", "l2", "duty", "tiny", "idle"],
    "seconds": ["2", "4", "8", "30", "60"],
}

NULL_WITHOUT_CHIP_SAMPLES = (
    "die_util_pct", "compute_util_pct", "memory_util_pct", "engine_util_pct", "limiting_unit",
    "limiting_class", "gap_points", "chip_coverage", "units", "diagnostics", "rates",
)


def address(report_text):
    return hashlib.sha256(report_text.encode()).hexdigest()[:12]


def report_text(report):
    return json.dumps(report, indent=2, ensure_ascii=False) + "\n"



# site_navigation's <workload>: the command's words cut to 40 characters, then a hash of
# its arguments, so commands that read alike stay apart.
def workload_slug(command):
    stem = "-".join(re.findall(r"[a-z0-9]+", " ".join(command).lower()))[:40].rstrip("-")
    digest = hashlib.sha256("".join(f"{arg}\0" for arg in command).encode()).hexdigest()
    return f"{stem}-{digest[:8]}"


def list_row(report, run_address, submitter):
    results = report["results"]
    gpu = report["gpu"]

    return {
        "address": run_address,
        "created_unix_s": report["created_unix_s"],
        "gpu": gpu["name"],
        "architecture": gpu["architecture"],
        "chip": gpu["chip"],
        "command": report["command"],
        "workload_slug": workload_slug(report["command"]),
        "elapsed_s": report["elapsed_s"],
        "gpu_util_pct": results["gpu_util_pct"],
        "die_util_pct": results["die_util_pct"],
        "limiting_unit": results["limiting_unit"],
        "chip_coverage": results["chip_coverage"],
        "submitter": submitter,
    }


def write_run(set_dir, report, csvs):
    """Writes `report` and `csvs` (file name to bytes) to a folder named by its address."""
    text = report_text(report)
    run_address = address(text)
    folder = set_dir / run_address
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "report.json").write_text(text)

    for name, data in csvs.items():
        (folder / name).write_bytes(data)

    return run_address


def write_index(out, name, rows):
    (out / f"{name}.json").write_text(json.dumps(rows, indent=1) + "\n")
    return rows


def real(out, run_folders):
    texts = [Path(f, "report.json").read_text() for f in run_folders]
    runs = sorted(zip(run_folders, texts, map(json.loads, texts)), key=lambda run: run[2]["created_unix_s"])
    rows = []

    for i, (folder, text, report) in enumerate(runs):
        run_address = address(text)
        shutil.copytree(folder, out / "real" / run_address, dirs_exist_ok=True)
        # 03_filter_and_search's contributor scenario: 9 runs by alice, the rest by bob.
        rows.append(list_row(report, run_address, "alice" if i < 9 else "bob"))

    return write_index(out, "real", rows), [report for _, _, report in runs]


def zipf_choice(rng, items):
    return rng.choices(items, weights=[1 / (i + 1) for i in range(len(items))])[0]


def synthetic_commands(rng, real_commands):
    generated = set()

    while len(generated) < SYNTHETIC_WORKLOADS:
        params = {k: rng.choice(v) for k, v in COMMAND_PARAMS.items()}
        generated.add(rng.choice(COMMAND_FAMILIES).format(**params))

    commands = [c.split() for c in sorted(generated)] + [list(c) for c in real_commands]
    rng.shuffle(commands)
    return commands


def scaled(value, factor):
    return None if value is None else min(100.0, value * factor)


def synthetic_report(rng, base, gpu, command, created):
    """`base` on another GPU and command, its chip numbers scaled together."""
    report = json.loads(report_text(base))
    results = report["results"]
    factor = rng.uniform(0.55, 1.15)

    report["diescope"]["version"] = SYNTHETIC_VERSION
    report["created_unix_s"] = created
    report["command"] = command
    report["elapsed_s"] = round(base["elapsed_s"] * rng.lognormvariate(0, 1.2), 9)
    report["exit_code"] = 0 if rng.random() > 0.01 else rng.choice([1, 2, 137])
    report["gpu"].update(name=gpu[0], architecture=gpu[1], chip=gpu[2], unit_table=gpu[3], pci_bus_id=None)
    report["notes"] = rng.sample(base["notes"], k=rng.randint(0, len(base["notes"])))

    for key in ("die_util_pct", "compute_util_pct", "memory_util_pct", "engine_util_pct"):
        results[key] = scaled(results[key], factor)

    for unit in results["units"] or []:
        unit["pct"] = scaled(unit["pct"], factor)

    results["gpu_util_pct"] = min(100.0, max(0.0, results["gpu_util_pct"] + rng.gauss(0, 4)))

    if rng.random() < 0.04:
        results["chip_coverage"] = rng.uniform(0.3, 0.89)

    if rng.random() < 0.01:
        results.update(dict.fromkeys(NULL_WITHOUT_CHIP_SAMPLES))

    if results["die_util_pct"] is not None:
        results["gap_points"] = results["gpu_util_pct"] - results["die_util_pct"]

    return report


def synthetic(out, bases):
    rng = random.Random("synthetic")
    gpus = sorted({tuple(b["gpu"][k] for k in ("name", "architecture", "chip", "unit_table")) for b in bases})
    gpus += EXTRA_GPUS
    rng.shuffle(gpus)
    commands = synthetic_commands(rng, sorted({tuple(b["command"]) for b in bases}))
    start = datetime.datetime(2026, 6, 1, tzinfo=datetime.timezone.utc).timestamp()
    end = datetime.datetime(2026, 10, 27, tzinfo=datetime.timezone.utc).timestamp()
    rows = []

    for _ in range(SYNTHETIC_RUNS):
        report = synthetic_report(
            rng, rng.choice(bases), zipf_choice(rng, gpus), zipf_choice(rng, commands),
            int(rng.uniform(start, end)),
        )
        submitter = None if rng.random() < 0.1 else zipf_choice(rng, LOGINS)
        rows.append(list_row(report, write_run(out / "synthetic", report, {}), submitter))

    return write_index(out, "synthetic", rows)


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", nargs="+", help="report folders `diescope run --report` wrote: the real set")
    parser.add_argument("--out", type=Path, default=Path("fixtures"), help="its sets are replaced; default fixtures")
    return parser.parse_args()


PROTOTYPE = Path(__file__).resolve().parents[1] / "docs/features/site_navigation/prototype"
SERVED = (*SETS, *(f"{name}.json" for name in SETS), "view")


def serve_folder(out):
    """Links to the prototype and the fixtures and nothing else, so serving this folder
    never serves the repository."""
    serve = out / "serve"
    shutil.rmtree(serve, ignore_errors=True)
    links = {"docs/features/site_navigation/prototype": PROTOTYPE}
    links |= {f"fixtures/{name}": (out / name).resolve() for name in SERVED}

    for link, target in links.items():
        (serve / link).parent.mkdir(parents=True, exist_ok=True)
        (serve / link).symlink_to(target)

    (serve / "index.html").write_text(
        '<!doctype html><meta charset="utf-8"><title>Diescope prototype</title>'
        '<meta http-equiv="refresh" content="0; url=docs/features/site_navigation/prototype/?data=real">\n'
    )
    return serve


def main():
    args = arguments()

    for name in SETS:
        shutil.rmtree(args.out / name, ignore_errors=True)

    args.out.mkdir(parents=True, exist_ok=True)
    real_rows, real_reports = real(args.out, args.runs)
    synthetic_rows = synthetic(args.out, real_reports)

    for name, rows in zip(SETS, (real_rows, synthetic_rows)):
        print(f"{name}: {len(rows)} runs in {args.out / name}")

    print(f"serve: python3 -m http.server -d {serve_folder(args.out)} <port>")


main()
