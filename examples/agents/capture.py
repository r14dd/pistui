"""Save traces from Langfuse as test fixtures, using the new read endpoints.

    uv run capture.py <name>=<trace-id> [<name>=<trace-id> ...]

Writes ../../tests/fixtures/<name>.json: {"traceId", "observations": [...], "scores": [...]},
the raw rows as the API returned them, all field groups.
"""

import collections
import json
import os
import re
import sys
from pathlib import Path

import httpx

OUT = Path(__file__).resolve().parents[2] / "tests" / "fixtures"
AUTH = (os.environ["LANGFUSE_PUBLIC_KEY"], os.environ["LANGFUSE_SECRET_KEY"])
HOST = os.environ["LANGFUSE_HOST"].rstrip("/")


def scrub(text: str) -> str:
    """The fixtures are public: drop this project's id and public key."""
    text = re.sub(r"pk-lf-[0-9a-f-]+", "pk-lf-REDACTED", text)
    return re.sub(r'("projectId": )"[^"]+"', r'\1"REDACTED"', text)


def pages(client: httpx.Client, path: str, params: dict) -> list[dict]:
    rows, cursor = [], None
    while True:
        q = dict(params, **({"cursor": cursor} if cursor else {}))
        r = client.get(f"{HOST}/api/public/{path}", params=q, auth=AUTH, timeout=60)
        if r.status_code != 200:
            print(f"  {path}: HTTP {r.status_code} {r.text[:160]}")
            return rows
        d = r.json()
        rows += d["data"]
        cursor = d.get("meta", {}).get("cursor")
        if not cursor:
            return rows


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    with httpx.Client() as c:
        for arg in sys.argv[1:]:
            name, tid = arg.split("=", 1)
            obs = pages(c, "v2/observations", {
                "traceId": tid, "limit": 1000,
                "fields": "core,basic,time,io,metadata,model,usage,prompt,metrics,trace_context",
            })
            scores = pages(c, "v3/scores", {"traceId": tid, "limit": 100})
            text = json.dumps({"traceId": tid, "observations": obs, "scores": scores}, indent=1, sort_keys=True)
            (OUT / f"{name}.json").write_text(scrub(text))
            kinds = collections.Counter(o["type"] for o in obs)
            levels = collections.Counter(o.get("level") for o in obs)
            print(f"{name}: {len(obs)} observations {dict(kinds)} levels {dict(levels)} scores {len(scores)}")


if __name__ == "__main__":
    main()
