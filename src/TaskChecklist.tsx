// The steps of the current job: orbiting dots on the step that is running (its label shimmers), a
// check that draws itself or an x for the ones that are over, how long each took, and a Stop
// button while it runs. v0.8.18: steps slide in, icons morph, the active label shines.

import { useEffect, useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import OrbitDots from "@/components/orb/OrbitDots";
import { AnimatedShinyText } from "@/components/magicui/animated-shiny-text";
import { elapsed, type Job } from "./job";

interface TaskChecklistProps {
  job: Job;
  onStop: () => void;
}

const ICON_SPRING = { type: "spring", stiffness: 520, damping: 24 } as const;

function StepIcon({ status }: { status: "active" | "done" | "error" | string }) {
  return (
    <AnimatePresence mode="wait" initial={false}>
      {status === "active" ? (
        <motion.span
          key="active"
          className="task-icon-inner"
          initial={{ scale: 0.4, opacity: 0 }}
          animate={{ scale: 1, opacity: 1 }}
          exit={{ scale: 0.4, opacity: 0 }}
          transition={{ duration: 0.16 }}
        >
          <OrbitDots
            label=""
            color="#c8fff6"
            glowColor="rgba(62, 224, 200, 0.7)"
            cellSize={4}
            gap={1.5}
          />
        </motion.span>
      ) : status === "done" ? (
        <motion.svg
          key="done"
          viewBox="0 0 16 16"
          width="16"
          height="16"
          initial={{ scale: 0.5, opacity: 0 }}
          animate={{ scale: 1, opacity: 1 }}
          transition={ICON_SPRING}
        >
          <motion.circle cx="8" cy="8" r="7" fill="rgba(62,224,200,0.16)" stroke="currentColor" strokeWidth="1" />
          <motion.path
            d="M4.6 8.4l2.3 2.3 4.5-5"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
            initial={{ pathLength: 0 }}
            animate={{ pathLength: 1 }}
            transition={{ duration: 0.34, ease: "easeOut", delay: 0.08 }}
          />
        </motion.svg>
      ) : (
        <motion.svg
          key="error"
          viewBox="0 0 16 16"
          width="16"
          height="16"
          initial={{ scale: 0.5, opacity: 0 }}
          animate={{ scale: 1, opacity: 1 }}
          transition={ICON_SPRING}
        >
          <motion.circle cx="8" cy="8" r="7" fill="rgba(255,180,168,0.14)" stroke="currentColor" strokeWidth="1" />
          <motion.path
            d="M5.4 5.4l5.2 5.2M10.6 5.4l-5.2 5.2"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.8"
            strokeLinecap="round"
            initial={{ pathLength: 0 }}
            animate={{ pathLength: 1 }}
            transition={{ duration: 0.3, ease: "easeOut", delay: 0.06 }}
          />
        </motion.svg>
      )}
    </AnimatePresence>
  );
}

export function formatThinkingElapsed(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  if (totalSec < 60) return `${totalSec}s`;
  const mins = Math.floor(totalSec / 60);
  const secs = totalSec % 60;
  return `${mins}m ${secs < 10 ? "0" : ""}${secs}s`;
}

export function TaskChecklist({ job, onStop }: TaskChecklistProps) {
  const running = !job.finished;
  const [now, setNow] = useState(Date.now());

  // A clock only while something runs; nothing ticks at idle.
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setNow(Date.now()), 250);
    return () => window.clearInterval(timer);
  }, [running]);

  if (job.steps.length === 0) return null;
  const firstStart = job.steps[0]?.startedAt ?? now;
  const totalElapsedMs = Math.max(0, now - firstStart);
  const showThinkingElapsed = running && totalElapsedMs >= 5000;
  return (
    <motion.section
      className="tasklist"
      aria-label="Progress"
      aria-live="polite"
      initial={{ opacity: 0, y: -8, scale: 0.98 }}
      animate={{ opacity: 1, y: 0, scale: 1 }}
      transition={{ type: "spring", stiffness: 380, damping: 30 }}
    >
      <ol>
        <AnimatePresence initial={false}>
          {job.steps.map((step) => (
            <motion.li
              key={step.id}
              layout="position"
              className={`task task-${step.status}`}
              initial={{ opacity: 0, x: -12 }}
              animate={{ opacity: 1, x: 0 }}
              transition={{ type: "spring", stiffness: 420, damping: 32 }}
            >
              <span className="task-icon" aria-hidden="true">
                <StepIcon status={step.status} />
              </span>
              <span className="task-label">
                {step.status === "active" ? (
                  <AnimatedShinyText
                    shimmerWidth={90}
                    className="mx-0 max-w-none dark:text-[#c8fff6]/80 dark:via-white"
                  >
                    {step.label}
                  </AnimatedShinyText>
                ) : (
                  step.label
                )}
                <span className="sr-only">
                  {step.status === "active" ? ", in progress" : step.status === "done" ? ", done" : ", stopped"}
                </span>
              </span>
              <span className="task-time">{elapsed(step, now)}</span>
            </motion.li>
          ))}
        </AnimatePresence>
      </ol>
      {running ? (
        <div className="task-footer-row">
          {showThinkingElapsed && (
            <span className="thinking-elapsed" aria-label="Elapsed thinking time">
              {formatThinkingElapsed(totalElapsedMs)}
            </span>
          )}
          <button type="button" className="task-stop orb-plain" onClick={onStop}>
            Stop
          </button>
        </div>
      ) : job.stopped ? (
        <p className="task-note">Stopped.</p>
      ) : null}
    </motion.section>
  );
}
