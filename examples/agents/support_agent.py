"""A fictional order-support agent on LangGraph, traced to Langfuse.

The model is scripted, so every run is identical, free and needs no model key.
Everything else is the real LangGraph runtime and the real Langfuse callback,
so the spans are the ones LangGraph produces in production.

    uv run support_agent.py <scenario>     one of the names in SCENARIOS
    uv run support_agent.py all
"""

import sys
import uuid
from typing import Any

from langchain_core.language_models.chat_models import BaseChatModel
from langchain_core.messages import AIMessage, HumanMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from langchain_core.tools import tool
from langfuse import get_client
from langfuse.langchain import CallbackHandler
from langgraph.graph import END, START, MessagesState, StateGraph
from langgraph.prebuilt import ToolNode

ORDERS = {
    "A-1001": {"status": "shipped", "carrier": "DHL", "eta": "2026-12-09", "total": 59.90},
    "A-1002": {"status": "delivered", "carrier": "UPS", "eta": None, "total": 129.00},
    "A-1003": {"status": "processing", "carrier": None, "eta": None, "total": 19.50},
}


@tool
def lookup_order(order_id: str) -> dict:
    """Look up an order by id."""
    if order_id not in ORDERS:
        raise ValueError(f"order {order_id} not found")
    return {"order_id": order_id, **ORDERS[order_id]}


@tool
def search_policy(query: str) -> list[str]:
    """Search the support policy documents."""
    return [
        "Refunds are available within 30 days of delivery for unused items.",
        "Delayed shipments are covered by the carrier guarantee after 7 days.",
    ]


@tool
def issue_refund(order_id: str, amount: float) -> dict:
    """Issue a refund for an order."""
    if amount > 100:
        raise PermissionError("403 Forbidden: refunds above 100.00 need manager approval")
    return {"order_id": order_id, "refunded": amount, "ref": "RF-" + order_id[-4:]}


TOOLS = [lookup_order, search_policy, issue_refund]


class ScriptedModel(BaseChatModel):
    """Replays a fixed list of replies. An Exception entry is raised instead."""

    script: list[Any]
    cursor: int = 0
    model_name: str = "scripted-gpt-4.1"

    @property
    def _llm_type(self) -> str:
        return "scripted"

    @property
    def _identifying_params(self) -> dict:
        return {"model_name": self.model_name}

    def _get_ls_params(self, stop=None, **kwargs):
        # Langfuse's callback reads the model name from here.
        return {"ls_provider": "openai", "ls_model_name": self.model_name, "ls_model_type": "chat"}

    def bind_tools(self, tools, **kwargs):
        return self

    def _generate(self, messages, stop=None, run_manager=None, **kwargs) -> ChatResult:
        step = self.script[self.cursor]
        self.cursor += 1
        if isinstance(step, Exception):
            raise step
        used = sum(len(str(m.content)) for m in messages) // 4 + 40
        step.usage_metadata = {
            "input_tokens": used,
            "output_tokens": len(str(step.content)) // 4 + 25 * len(step.tool_calls) + 10,
            "total_tokens": 0,
        }
        step.usage_metadata["total_tokens"] = (
            step.usage_metadata["input_tokens"] + step.usage_metadata["output_tokens"]
        )
        step.response_metadata = {"model_name": self.model_name}
        return ChatResult(generations=[ChatGeneration(message=step)])


def call(name: str, args: dict) -> AIMessage:
    return AIMessage(content="", tool_calls=[{"name": name, "args": args, "id": "call_" + uuid.uuid4().hex[:8]}])


def say(text: str) -> AIMessage:
    return AIMessage(content=text)


def build_graph(model: ScriptedModel):
    def agent(state: MessagesState):
        return {"messages": [model.invoke(state["messages"])]}

    def route(state: MessagesState):
        return "tools" if state["messages"][-1].tool_calls else END

    g = StateGraph(MessagesState)
    g.add_node("agent", agent)
    g.add_node("tools", ToolNode(TOOLS, handle_tool_errors=True))
    g.add_edge(START, "agent")
    g.add_conditional_edges("agent", route, ["tools", END])
    g.add_edge("tools", "agent")
    return g.compile()


# Each scenario: tags, and a list of turns; each turn is (user message, scripted model replies).
def scenario_ok():
    return ["ok"], [
        ("Where is order A-1001 and is it going to be late?", [
            call("lookup_order", {"order_id": "A-1001"}),
            call("search_policy", {"query": "delayed shipment guarantee"}),
            say("Order A-1001 shipped with DHL and should arrive on 2026-12-09. "
                "If it is more than 7 days late the carrier guarantee applies."),
        ]),
    ]


def scenario_tool_error():
    return ["error"], [
        ("Refund my order A-1002 please, it was 129.00.", [
            call("lookup_order", {"order_id": "A-1002"}),
            call("issue_refund", {"order_id": "A-1002", "amount": 129.0}),
            say("The refund needs manager approval because it is above 100.00. "
                "I have not issued it; a manager will review order A-1002."),
        ]),
    ]


def scenario_run_fails():
    return ["error", "crash"], [
        ("Where is order A-1003?", [
            call("lookup_order", {"order_id": "A-1003"}),
            RuntimeError("upstream model timeout after 30s"),
        ]),
    ]


def scenario_session():
    return ["session"], [
        ("Where is order A-1001?", [
            call("lookup_order", {"order_id": "A-1001"}),
            say("Order A-1001 shipped with DHL, arriving 2026-12-09."),
        ]),
        ("Can I return it once it arrives?", [
            call("search_policy", {"query": "returns"}),
            say("Yes, items can be returned within 30 days of delivery if unused."),
        ]),
        ("Refund it now, it is 59.90.", [
            call("issue_refund", {"order_id": "A-1001", "amount": 59.9}),
            say("Done: refund RF-1001 for 59.90 has been issued."),
        ]),
    ]


def scenario_big():
    replies: list[Any] = []
    for i in range(24):
        replies.append(call("lookup_order", {"order_id": ["A-1001", "A-1002", "A-1003"][i % 3]}))
    replies.append(say("I checked every order three times over. All three are consistent."))
    return ["big"], [("Audit all my orders, check each one repeatedly.", replies)]


SCENARIOS = {
    "ok": scenario_ok,
    "tool_error": scenario_tool_error,
    "run_fails": scenario_run_fails,
    "session": scenario_session,
    "big": scenario_big,
}


def run(name: str) -> list[str]:
    tags, turns = SCENARIOS[name]()
    session = f"{name}-{uuid.uuid4().hex[:6]}"
    history: list = []
    trace_ids = []
    for user_text, replies in turns:
        graph = build_graph(ScriptedModel(script=replies))
        handler = CallbackHandler()
        history.append(HumanMessage(user_text))
        try:
            out = graph.invoke(
                {"messages": history},
                config={
                    "callbacks": [handler],
                    "run_name": "support-agent",
                    "recursion_limit": 200,
                    "metadata": {
                        "langfuse_session_id": session,
                        "langfuse_user_id": "user-demo-17",
                        "langfuse_tags": ["synthetic", *tags],
                    },
                },
            )
            history = out["messages"]
        except Exception as e:  # the failure is the point of that scenario
            print(f"  run raised: {e}")
        trace_ids.append(handler.last_trace_id)
    get_client().flush()
    return trace_ids


if __name__ == "__main__":
    wanted = sys.argv[1] if len(sys.argv) > 1 else "ok"
    for n in (SCENARIOS if wanted == "all" else [wanted]):
        for tid in run(n):
            print(f"{n}\t{tid}")
