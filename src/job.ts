// The steps of whatever Sidekix is doing right now, shown as a checklist at the top of the chat.
// Generic on purpose: a later tool loop can push its own steps with `pushStep`.

export type StepStatus = "active" | "done" | "error";

export interface JobStep {
  id: string;
  label: string;
  status: StepStatus;
  startedAt: number;
  endedAt?: number;
  toolCount?: number;
}

export interface Job {
  /** Changes with every new job, so a late timer never clears the wrong one. */
  token: number;
  steps: JobStep[];
  /** The chat request to cancel when Stop is pressed, once there is one. */
  requestId?: number;
  finished: boolean;
  stopped: boolean;
}

let tokens = 0;

export function newJob(): Job {
  tokens += 1;
  return { token: tokens, steps: [], finished: false, stopped: false };
}

/** Close the active step (done) and start a new one. Same id twice just relabels it. */
export function pushStep(job: Job, id: string, label: string, now = Date.now(), toolCount?: number): Job {
  const active = job.steps.find((step) => step.status === "active");
  if (active?.id === id) return relabel(job, id, label);
  const steps = job.steps.map((step) =>
    step.status === "active" ? { ...step, status: "done" as const, endedAt: now } : step,
  );
  return { ...job, steps: [...steps, { id, label, status: "active", startedAt: now, toolCount }] };
}

export function relabel(job: Job, id: string, label: string): Job {
  return { ...job, steps: job.steps.map((step) => (step.id === id ? { ...step, label } : step)) };
}

/** End the job: the active step gets a check, or an x when it failed or was stopped. */
export function finishJob(job: Job, ok: boolean, now = Date.now(), stopped = false): Job {
  const steps = job.steps.map((step) =>
    step.status === "active" ? { ...step, status: ok ? ("done" as const) : ("error" as const), endedAt: now } : step,
  );
  return { ...job, steps, finished: true, stopped: job.stopped || stopped };
}

export function activeStep(job: Job | null): JobStep | undefined {
  return job?.steps.find((step) => step.status === "active");
}

export function elapsed(step: JobStep, now = Date.now()): string {
  const ms = Math.max(0, (step.endedAt ?? now) - step.startedAt);
  return `${(ms / 1000).toFixed(1)}s`;
}
