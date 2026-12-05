"use client"

import * as React from "react"
import { CodeBlock } from "./CodeBlock"
import { ArrowRight, MessageSquareQuote, Code, Sparkles } from "lucide-react"

const DEMOS = [
  {
    id: "roles",
    label: "Actions & Roles",
    thought: "Transfer 500 dollars from the savings account into the checking account.",
    code: `call transfer(amount: 500, from: savings, into: checking)`
  },
  {
    id: "decisions",
    label: "Decisions",
    thought: "Let the base fare be 0 if the passenger is an infant, 15 if they are a senior, or 30 otherwise.",
    code: `let base_fare be when passenger is infant then 0 \n  otherwise (when passenger is senior then 15 otherwise 30)`
  },
  {
    id: "pipelines",
    label: "Data Flow",
    thought: "Take the incoming order, apply the volume discount, add the state tax, and yield the result.",
    code: `take incoming order\n  then call apply volume discount(to: it)\n  then call add state tax(on: it)\n  yield it`
  },
  {
    id: "outcomes",
    label: "Safe Outcomes",
    thought: "Read the configuration from disk. If it succeeds, use the data. If it fails because it's missing, use the default settings instead.",
    code: `let config be when call read config(from: "app.json")\n  is perfect with data then data\n  is imperfect with missing then default_config`
  }
]

export function NarrativeDemo() {
  const [activeIndex, setActiveIndex] = React.useState(0)
  const activeDemo = DEMOS[activeIndex]

  return (
    <div className="flex flex-col gap-10 py-12 w-full max-w-6xl mx-auto px-4 mt-8 mb-4 border-b border-zinc-200 dark:border-zinc-800">
      <div className="flex flex-col items-center text-center gap-5 mb-2">
        <h2 className="text-3xl sm:text-4xl md:text-5xl font-bold tracking-tight text-zinc-900 dark:text-zinc-50">
          Code at the speed of thought.
        </h2>
        <p className="text-zinc-600 dark:text-zinc-400 text-base md:text-lg max-w-2xl">
          No cryptic abbreviations or positional blindness. In Rava, human intent maps directly
          to verifiable mathematical execution. Let's look side-by-side.
        </p>
      </div>

      {/* Demo Selector Tabs */}
      <div className="flex justify-center mb-6">
        <div className="flex flex-nowrap overflow-x-auto bg-zinc-100 dark:bg-zinc-900/80 p-1.5 rounded-full border border-zinc-200 dark:border-zinc-800 shrink-0 shadow-sm max-w-full">
          {DEMOS.map((demo, idx) => (
            <button
              key={demo.id}
              onClick={() => setActiveIndex(idx)}
              className={`px-4 md:px-6 py-2 md:py-2.5 rounded-full text-xs md:text-sm font-semibold transition-all shrink-0 ${
                idx === activeIndex
                  ? "bg-white text-zinc-950 dark:bg-zinc-800 dark:text-zinc-50 shadow-sm ring-1 ring-zinc-200 dark:ring-zinc-700"
                  : "text-zinc-500 hover:text-zinc-900 dark:text-zinc-400 dark:hover:text-zinc-200"
              }`}
            >
              {demo.label}
            </button>
          ))}
        </div>
      </div>

      <div className="grid lg:grid-cols-2 gap-6 items-stretch">
        {/* Human Thought Card */}
        <div className="flex flex-col rounded-3xl border border-zinc-200 dark:border-zinc-800 bg-white dark:bg-zinc-950 p-8 md:p-10 shadow-sm relative overflow-hidden group">
          <div className="absolute -top-4 -right-4 p-6 opacity-[0.03] dark:opacity-[0.05] group-hover:scale-110 transition-transform duration-700">
            <MessageSquareQuote className="w-48 h-48 text-zinc-900 dark:text-white" />
          </div>
          <div className="flex items-center gap-2 text-xs font-bold uppercase tracking-wider text-amber-600 dark:text-amber-500 mb-8 z-10">
            <Sparkles className="w-4 h-4" />
            Human Narrative
          </div>
          <div className="flex-1 flex items-center z-10">
            <p className="text-xl sm:text-2xl md:text-3xl font-medium leading-relaxed text-zinc-800 dark:text-zinc-200 indent-2">
              "{activeDemo.thought}"
            </p>
          </div>
        </div>

        {/* Rava Syntax Card */}
        <div className="flex flex-col rounded-3xl border border-zinc-200 dark:border-zinc-800 bg-[#fafafa] dark:bg-[#0c0c0e] p-8 md:p-10 shadow-inner relative overflow-hidden group">
          <div className="absolute -bottom-10 -right-10 p-6 opacity-[0.04] dark:opacity-[0.06] group-hover:scale-110 transition-transform duration-700">
            <Code className="w-48 h-48 text-emerald-600 dark:text-emerald-400" />
          </div>
          <div className="flex items-center gap-2 text-xs font-bold uppercase tracking-wider text-emerald-600 dark:text-emerald-500 mb-8 z-10">
            <ArrowRight className="w-4 h-4" />
            Rava Syntax
          </div>
          <div className="flex-1 flex items-center w-full relative z-10">
            <div className="w-full">
              <CodeBlock code={activeDemo.code} language="rava" />
            </div>
          </div>
        </div>
      </div>
    </div>
  )
}
