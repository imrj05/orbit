#!/usr/bin/env python3
"""A stand-in for `pi` that `scripts/run-perf.py` points Orbit at.

It loads a 10,000-message chat, then streams one reply of 100 pieces, 50 ms
apart. The text is made up and nothing touches the network.
"""
import json
import sys
import time

MESSAGES = 10_000
PIECES = 100
PIECE_EVERY = 0.05


def emit(**event):
    print(json.dumps(event), flush=True)


def chat():
    return {
        "messages": [
            {
                "role": "user" if i % 2 else "assistant",
                "content": [
                    {
                        "type": "text",
                        "text": f"Message {i} — Review the **transcript** and verify "
                        "`scroll_offset` for this row.",
                    }
                ],
            }
            for i in range(1, MESSAGES + 1)
        ]
    }


def main():
    if "--version" in sys.argv:
        print("1.11.0")
        return
    if "rpc" not in sys.argv:
        return
    started = False
    for line in sys.stdin:
        request = json.loads(line)
        command = request["type"]
        emit(
            type="response",
            id=request.get("id"),
            success=True,
            command=command,
            data=chat() if command == "get_messages" else {},
        )
        if command == "get_state" and not started:
            started = True
            time.sleep(1)
            emit(type="response", id="fixture", success=True, command="get_messages", data=chat())
            time.sleep(3)
            emit(type="agent_start")
            for i in range(PIECES):
                emit(
                    type="message_update",
                    assistantMessageEvent={"type": "text_delta", "delta": f"Row **{i}**. "},
                )
                time.sleep(PIECE_EVERY)
            emit(type="agent_end", willRetry=False)
            emit(type="agent_settled")


if __name__ == "__main__":
    main()
