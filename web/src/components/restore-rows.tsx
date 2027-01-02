import type { ReactNode } from "react"

import { useT } from "@/i18n"
import { hiddenRestores, hideRestore } from "@/lib/stores"
import { Button } from "@zeabur-oss/design-system/components/button"
import type { Tone } from "@zeabur-oss/design-system/variants/tone"
import { StatusDot } from "@/components/status"
import { ListRow } from "@zeabur-oss/design-system/components/list-row"
import { Section } from "@/components/section"

/** The restores still worth a look: each until the person hides it. */
export function useShownRestores<T>(restores: T[], keyOf: (restore: T) => string) {
  const hidden = hiddenRestores.useValue()
  return {
    shown: restores.filter((r) => !hidden.includes(keyOf(r))),
    hide: (restore: T) => hideRestore(keyOf(restore)),
  }
}

/** One card for how far each restore is and what is left to do, at the top of the page it started
 * on. Its rows decide for themselves whether there is something to say. */
export function RestoreRows({ children }: { children: ReactNode }) {
  const t = useT()
  return (
    <Section title={t("restore.action")} className="not-has-[li]:hidden">
      <ul className="flex flex-col divide-y divide-rule">{children}</ul>
    </Section>
  )
}

export function RestoreRow({
  tone,
  title,
  note,
  sub,
  children,
}: {
  tone: Tone
  title: string
  /** Whole sentences, on lines of their own. */
  note?: string
  /** Its parts, joined; the empty ones are left out. */
  sub: (string | false | null | undefined)[]
  children?: ReactNode
}) {
  const t = useT()
  return (
    <ListRow
      leading={<StatusDot health={tone} />}
      title={title}
      description={
        <>
          {note ? <span className="block">{note}</span> : null}
          {sub.filter(Boolean).join(t("common.sep"))}
        </>
      }
      actions={children}
    />
  )
}

export function HideButton({ onHide }: { onHide: () => void }) {
  const t = useT()
  return (
    <Button variant="ghost" onClick={onHide}>
      {t("restore.hide")}
    </Button>
  )
}
