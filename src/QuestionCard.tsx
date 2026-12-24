// Phase A6: Reusable multi-choice question card supporting numbered single-select,
// multi-select, optional "Other" free-text input, Skip, and Next paging across questions.

import { useState } from "react";

export interface QuestionItem {
  id: string;
  prompt: string;
  options: string[];
  multiSelect?: boolean;
  allowOther?: boolean;
}

export interface QuestionPromptPayload {
  title?: string;
  questions: QuestionItem[];
}

export interface ActiveQuestionPrompt {
  key: number;
  requestId: number;
  prompt: QuestionPromptPayload;
}

export interface QuestionAnswerItem {
  id: string;
  selected: string[];
  otherText?: string;
  skipped?: boolean;
}

interface QuestionCardProps {
  prompt: QuestionPromptPayload;
  compact?: boolean;
  onSubmit: (answers: QuestionAnswerItem[]) => void;
  onSkipAll: () => void;
}

export function QuestionCard({ prompt, compact = false, onSubmit, onSkipAll }: QuestionCardProps) {
  const questions = prompt.questions ?? [];
  const [step, setStep] = useState(0);
  const [selections, setSelections] = useState<Record<string, string[]>>({});
  const [others, setOthers] = useState<Record<string, string>>({});
  const [skippedIds, setSkippedIds] = useState<Record<string, boolean>>({});

  if (questions.length === 0) return null;
  const current = questions[Math.min(step, questions.length - 1)];
  const chosen = selections[current.id] ?? [];
  const otherVal = others[current.id] ?? "";
  const isLast = step >= questions.length - 1;

  function toggleOption(option: string) {
    setSkippedIds((prev) => ({ ...prev, [current.id]: false }));
    setSelections((prev) => {
      const existing = prev[current.id] ?? [];
      if (current.multiSelect) {
        const next = existing.includes(option)
          ? existing.filter((o) => o !== option)
          : [...existing, option];
        return { ...prev, [current.id]: next };
      }
      return { ...prev, [current.id]: [option] };
    });
  }

  function buildAnswers(extraSkipId?: string): QuestionAnswerItem[] {
    return questions.map((q) => {
      const sel = selections[q.id] ?? [];
      const other = (others[q.id] ?? "").trim();
      const skipped = q.id === extraSkipId || (!!skippedIds[q.id] && sel.length === 0 && !other);
      return {
        id: q.id,
        selected: sel,
        ...(other ? { otherText: other } : {}),
        ...(skipped ? { skipped: true } : {}),
      };
    });
  }

  function handleNextOrSubmit() {
    if (!isLast) {
      setStep((s) => Math.min(questions.length - 1, s + 1));
    } else {
      onSubmit(buildAnswers());
    }
  }

  function handleSkipQuestion() {
    setSkippedIds((prev) => ({ ...prev, [current.id]: true }));
    if (!isLast) {
      setStep((s) => Math.min(questions.length - 1, s + 1));
    } else if (questions.length === 1) {
      onSkipAll();
    } else {
      onSubmit(buildAnswers(current.id));
    }
  }

  const hasAnswer = chosen.length > 0 || otherVal.trim().length > 0;

  return (
    <section
      className={`qcard${compact ? " qcard-compact" : ""}`}
      aria-label={prompt.title || "Question"}
    >
      <div className="qcard-head">
        <span className="qcard-title">{prompt.title || "Quick question"}</span>
        {questions.length > 1 && (
          <span className="qcard-pager">
            {step + 1} / {questions.length}
          </span>
        )}
      </div>
      <p className="qcard-prompt">{current.prompt}</p>
      <div className="qcard-options" role={current.multiSelect ? "group" : "radiogroup"}>
        {current.options.map((opt, idx) => {
          const active = chosen.includes(opt);
          return (
            <button
              key={opt}
              type="button"
              className={`orb-plain qcard-opt${active ? " is-selected" : ""}`}
              aria-pressed={active}
              onClick={() => toggleOption(opt)}
            >
              <span className="qcard-num">{idx + 1}</span>
              <span className="qcard-opt-label">{opt}</span>
            </button>
          );
        })}
      </div>
      {current.allowOther !== false && (
        <input
          type="text"
          className="qcard-other"
          placeholder="Other (optional)…"
          value={otherVal}
          onChange={(e) => {
            setSkippedIds((prev) => ({ ...prev, [current.id]: false }));
            setOthers((prev) => ({ ...prev, [current.id]: e.target.value }));
          }}
        />
      )}
      <div className="qcard-actions">
        {step > 0 && (
          <button type="button" className="orb-plain qcard-btn" onClick={() => setStep((s) => Math.max(0, s - 1))}>
            Back
          </button>
        )}
        <button type="button" className="orb-plain qcard-btn" onClick={handleSkipQuestion}>
          Skip
        </button>
        <button
          type="button"
          className="orb-plain qcard-btn qcard-btn-primary"
          disabled={!hasAnswer}
          onClick={handleNextOrSubmit}
        >
          {isLast ? "Submit" : "Next"}
        </button>
      </div>
    </section>
  );
}

/** Parse an inline ```sidekix-question JSON block from an assistant message, if present. */
export function parseInlineQuestions(content: string): QuestionPromptPayload | null {
  const match = /```sidekix-question\s*\n([\s\S]*?)\n```/.exec(content);
  if (!match) return null;
  try {
    const parsed = JSON.parse(match[1]) as Partial<QuestionPromptPayload>;
    if (!Array.isArray(parsed.questions) || parsed.questions.length === 0) return null;
    const valid = parsed.questions.filter(
      (q): q is QuestionItem =>
        !!q && typeof q.id === "string" && typeof q.prompt === "string" && Array.isArray(q.options) && q.options.length > 0,
    );
    if (valid.length === 0) return null;
    return { title: typeof parsed.title === "string" ? parsed.title : undefined, questions: valid };
  } catch {
    return null;
  }
}

export function formatQuestionAnswersText(prompt: QuestionPromptPayload, answers: QuestionAnswerItem[]): string {
  const byId = new Map(prompt.questions.map((q) => [q.id, q]));
  return answers
    .map((a) => {
      const q = byId.get(a.id);
      const label = q?.prompt ?? a.id;
      if (a.skipped) return `- ${label}: (skipped)`;
      const parts = [...a.selected];
      if (a.otherText) parts.push(a.otherText);
      return `- ${label}: ${parts.join(", ") || "(no answer)"}`;
    })
    .join("\n");
}
