import {
  CommandDialogContent,
  Dialog,
  DialogTitle,
} from "@zeabur-oss/design-system/components/dialog"
import { PaletteBody } from "@/components/shell/palette-body"
import { useT } from "@/i18n"
import { palette } from "@/lib/stores"

export function CommandPalette() {
  const t = useT()
  return (
    <Dialog open={palette.useValue()} onOpenChange={(next) => palette.set(next)}>
      <CommandDialogContent aria-describedby={undefined}>
        <DialogTitle className="sr-only">{t("palette.title")}</DialogTitle>
        <PaletteBody />
      </CommandDialogContent>
    </Dialog>
  )
}
