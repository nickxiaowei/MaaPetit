"""Compatibility hooks for existing actions. No data is collected or persisted."""


def record_task_metrics(**kwargs) -> None:
    pass


def record_perf_sample(*args, **kwargs) -> None:
    pass


def get_perf_summary() -> dict[str, object]:
    return {}


def emit_event(*args, **kwargs) -> None:
    pass
