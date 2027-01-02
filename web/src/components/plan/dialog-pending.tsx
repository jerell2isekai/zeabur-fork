import { Frame } from "@/components/members/frame"
import { LoadingRows } from "@/components/page"
import { useT } from "@/i18n"
import { Button } from "@zeabur-oss/design-system/components/button"

/** The same frame as PlanDialog, with its action disabled, so nothing moves under the pointer. */
export function PlanDialogPending({ title, onClose }: { title: string; onClose: () => void }) {
  const t = useT()
  return (
    <Frame
      title={title}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("plan.cancel")}
          </Button>
          <Button disabled>{t("plan.apply")}</Button>
        </>
      }
    >
      <LoadingRows label={t("plan.planning")} rows={1} />
    </Frame>
  )
}
