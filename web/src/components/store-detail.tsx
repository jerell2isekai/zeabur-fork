// Parts of the pages of what an operator runs: databases and object storage.
import { type ReactNode } from "react"

import { EventList } from "@/components/events"
import { useT } from "@/i18n"
import { isWarning, type Event } from "@/model/service"
import { Section } from "@/components/section"
import { More } from "@/components/bits"

export function Warnings({ events, onEvents }: { events: Event[]; onEvents: () => void }) {
  const t = useT()
  const warnings = events.filter(isWarning)
  if (warnings.length === 0) return null
  return (
    <Section
      title={t("overview.warnings")}
      action={<More onClick={onEvents}>{t("common.all")}</More>}
    >
      <div className="px-4">
        <EventList events={warnings} limit={3} compact plain />
      </div>
    </Section>
  )
}

/** Rows in a card, labels and values at the summary card's facts' x. */
export function CardRows({ children }: { children: ReactNode }) {
  return (
    <dl className="flex flex-col divide-y divide-rule rounded-lg border border-border bg-card">
      {children}
    </dl>
  )
}

export function CardRow({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 items-center gap-x-4 px-4 py-1.5">
      <dt className="w-fact-label shrink-0 type-meta text-muted-foreground">{label}</dt>
      <dd className="flex min-h-8 min-w-0 flex-1 items-center gap-2">{children}</dd>
    </div>
  )
}
