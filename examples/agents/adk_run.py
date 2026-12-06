"""Run the on-call ADK agent (from ../../../adk-eval-agent) and export its traces to Langfuse.

Needs GOOGLE_API_KEY and the Langfuse variables in the environment:

    set -a; . ~/dev/personal/adk-eval-agent/oncall_agent/.env; . ~/.zshenv; set +a
    uv run --project ~/dev/personal/adk-eval-agent \
        --with opentelemetry-exporter-otlp-proto-http==1.45.2 python adk_run.py
"""

import asyncio
import base64
import os
import sys

HOST = os.environ["LANGFUSE_HOST"].rstrip("/")
token = base64.b64encode(
    f"{os.environ['LANGFUSE_PUBLIC_KEY']}:{os.environ['LANGFUSE_SECRET_KEY']}".encode()
).decode()
os.environ["OTEL_EXPORTER_OTLP_ENDPOINT"] = f"{HOST}/api/public/otel"
os.environ["OTEL_EXPORTER_OTLP_PROTOCOL"] = "http/protobuf"
os.environ["OTEL_EXPORTER_OTLP_HEADERS"] = (
    f"Authorization=Basic {token},x-langfuse-ingestion-version=4"
)
os.environ.setdefault("OTEL_SERVICE_NAME", "oncall-agent")
# Without these ADK records no prompts, tool arguments or results on its spans.
os.environ.setdefault("ADK_EXPERIMENTAL_TELEMETRY", "true")
os.environ.setdefault("OTEL_SEMCONV_STABILITY_OPT_IN", "gen_ai_latest_experimental")
os.environ.setdefault("OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT", "SPAN_ONLY")

sys.path.insert(0, os.path.expanduser("~/dev/personal/adk-eval-agent"))

from google.adk.runners import Runner  # noqa: E402
from google.adk.sessions import InMemorySessionService  # noqa: E402
from google.adk.telemetry.setup import maybe_set_otel_providers  # noqa: E402
from google.genai import types  # noqa: E402
from opentelemetry import trace  # noqa: E402

from oncall_agent.agent import root_agent  # noqa: E402

SCENARIOS = {
    "adk_status": ["Is the auth service healthy, and if not, why is it failing?"],
    "adk_tool_error": ["Please restart the auth service."],
}


async def run(name: str, prompts: list[str]) -> None:
    sessions = InMemorySessionService()
    runner = Runner(agent=root_agent, app_name="oncall", session_service=sessions)
    sid = f"{name}-1"
    await sessions.create_session(app_name="oncall", user_id="user-demo-17", session_id=sid)
    for p in prompts:
        msg = types.Content(role="user", parts=[types.Part(text=p)])
        async for ev in runner.run_async(user_id="user-demo-17", session_id=sid, new_message=msg):
            if ev.is_final_response() and ev.content and ev.content.parts:
                print(f"{name}: {ev.content.parts[0].text}")


async def main() -> None:
    maybe_set_otel_providers()
    wanted = sys.argv[1:] or list(SCENARIOS)
    for n in wanted:
        await run(n, SCENARIOS[n])
    provider = trace.get_tracer_provider()
    if hasattr(provider, "force_flush"):
        provider.force_flush(30000)


asyncio.run(main())
