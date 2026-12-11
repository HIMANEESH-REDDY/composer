"""Independent, manually authored bounded workflow glue."""
from dataclasses import dataclass

@dataclass(frozen=True)
class RunResult:
    passed: bool
    attempts: int
    output: str
    feedback: tuple[str, ...]
    status: str

def run(objective, executor, evaluator, *, max_attempts=3):
    if not isinstance(objective, str) or not objective.strip():
        raise ValueError("objective required")
    if type(max_attempts) is not int or not 1 <= max_attempts <= 10:
        raise ValueError("attempt budget must be 1..10")
    history = []
    output = ""
    for attempt in range(1, max_attempts + 1):
        try:
            candidate = executor(objective, tuple(history))
            if not isinstance(candidate, str) or not candidate.strip():
                history.append("invalid candidate")
                continue
            output = candidate
            accepted, feedback = evaluator(objective, candidate)
            if type(accepted) is not bool or not isinstance(feedback, str):
                raise ValueError("invalid evaluator result")
            history.append(feedback)
            if accepted:
                return RunResult(True, attempt, output, tuple(history), "passed")
        except Exception:
            return RunResult(False, attempt, output, tuple(history), "execution_or_evaluation_error")
    return RunResult(False, max_attempts, output, tuple(history), "budget_exhausted")
