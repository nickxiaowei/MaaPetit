from __future__ import annotations

import json
import os
from pathlib import Path
import re


_JSONC_TOKEN = re.compile(r'"(?:[^"\\]|\\[\s\S])*"|//[^\r\n]*|/\*[\s\S]*?\*/|[^\s]')


def read_json(path: Path) -> dict:
    content = path.read_text(encoding="utf-8-sig")
    try:
        return json.loads(content)
    except json.JSONDecodeError:
        pass

    # Leave quoted strings intact and replace syntax extensions with spaces.
    normalized = list(content)
    previous = None
    trailing_comma = None
    for match in _JSONC_TOKEN.finditer(content):
        token = match[0]
        if token.startswith(("//", "/*")):
            normalized[match.start():match.end()] = [ch if ch in "\r\n" else " " for ch in token]
            continue
        if trailing_comma is not None and token in ("}", "]"):
            normalized[trailing_comma] = " "
        trailing_comma = (
            match.start() if token == "," and previous not in (None, "[", "{", ":", ",")
            else None
        )
        previous = token
    return json.loads("".join(normalized))


def parse_custom_param(payload, label: str = "参数") -> dict:
    value = json.loads(payload or "{}") if isinstance(payload, str) else payload
    if value is None:
        return {}
    if not isinstance(value, dict):
        raise ValueError(f"{label}必须是对象。")
    return value


def node_action_params(context, name: str) -> dict:
    node = context.get_node_data(name) or {}
    action = node.get("action", {})
    value = (action.get("param", {}).get("custom_action_param", {}) if isinstance(action, dict)
             else node.get("custom_action_param", {}))
    return parse_custom_param(value, f"{name} 的动作参数")


def mxu_config(root: Path) -> dict | None:
    path = root / "config" / "mxu-MaaPetit.json"
    return read_json(path) if path.is_file() else None


def active_instance(root: Path) -> tuple[str, dict] | None:
    config = mxu_config(root)
    if config is None:
        return None
    instance = next((item for item in config.get("instances", [])
                     if item.get("id") == config.get("lastActiveInstanceId")), None)
    return ("mxu", instance) if instance else None


def active_controller(root: Path) -> dict | None:
    """The submitted controller overrides the tab currently saved by the UI."""
    value = os.environ.get("PI_CONTROLLER")
    if value is not None:
        try:
            controller = json.loads(value)
            return controller if isinstance(controller, dict) else None
        except (ValueError, TypeError):
            return None
    saved = active_instance(root)
    if saved is None:
        return None
    return next((item for item in read_json(root / "interface.json").get("controller", [])
                 if item.get("name") == saved[1].get("controllerName")), None)


def supports_foreground_inputs(controller):
    if not isinstance(controller, dict):
        return False
    if controller.get("type") == "Linux":
        linux = controller.get("linux")
        return isinstance(linux, dict) and linux.get("input") in {"Libei", "UInput", "Wlr"}
    if controller.get("type") != "Win32":
        return False
    win32 = controller.get("win32")
    allowed = {"Seize", "SeizeWithBlockInput"}
    return (isinstance(win32, dict) and win32.get("mouse") in allowed
            and win32.get("keyboard") in allowed)


def task_options(task: dict, definitions: dict) -> dict:
    options = []
    for name, value in task.get("optionValues", {}).items():
        definition = definitions.get(name, {})
        item = {"name": name}
        kind = value.get("type")
        if kind == "input":
            item["data"] = value.get("values", {})
        elif kind == "checkbox":
            item["selected_cases"] = value.get("caseNames", [])
        elif kind in {"select", "switch"}:
            chosen = value.get("caseName") if kind == "select" else ("Yes" if value.get("value") else "No")
            item["index"] = next((i for i, case in enumerate(definition.get("cases", []))
                                  if case["name"] == chosen), None)
        options.append(item)
    return {"name": task["taskName"], "option": options}
