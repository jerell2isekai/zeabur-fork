// A section of the cluster page: a heading with its count and an action at the right, then the
// section's own content, loading, empty or permission state.
import type { ComponentProps, Dispatch, SetStateAction } from "react"
import XIcon from "~icons/ph/x"

import { GateTip } from "@/components/gate"
import { useT } from "@/i18n"
import type { Gate } from "@/components/gate"
import { Button } from "@zeabur-oss/design-system/components/button"
import { Section as PageSection } from "@zeabur-oss/design-system/components/section"

/** `id` is the section's, for a link to it. */
export function Section({
  id,
  ...props
}: Omit<ComponentProps<typeof PageSection>, "id"> & { id: string }) {
  return (
    <div id={id} className="scroll-mt-6">
      <PageSection {...props} />
    </div>
  )
}

/** The button that removes row `index` of a section form's list. */
export function RemoveRowButton<Row>({
  label,
  index,
  setRows,
}: {
  label: string
  index: number
  setRows: Dispatch<SetStateAction<Row[]>>
}) {
  return (
    <Button
      type="button"
      icon
      variant="ghost"
      aria-label={label}
      title={label}
      onClick={() => setRows((list) => list.filter((_, i) => i !== index))}
    >
      <XIcon aria-hidden="true" />
    </Button>
  )
}

/** A section form's buttons: cancel, when it can be closed, and review. */
export function FormButtons({ gate, onCancel }: { gate: Gate; onCancel?: () => void }) {
  const t = useT()
  return (
    <div className="flex justify-end gap-2">
      {onCancel ? (
        <Button variant="ghost" type="button" onClick={onCancel}>
          {t("clusterBackups.cancel")}
        </Button>
      ) : null}
      <GateTip gate={gate}>
        <Button type="submit">{t("edit.review")}</Button>
      </GateTip>
    </div>
  )
}
