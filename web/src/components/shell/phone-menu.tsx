import type { ReactNode } from "react"
import XIcon from "~icons/ph/x"

import { useT } from "@/i18n"
import { mobileNav } from "@/lib/stores"
import { Button } from "@zeabur-oss/design-system/components/button"
import { Dialog, DialogContent, DialogTitle } from "@zeabur-oss/design-system/components/dialog"

/** The sidebar on a phone, as a sheet at the left edge. */
export function PhoneMenu({ children }: { children: ReactNode }) {
  const t = useT()
  return (
    <Dialog open={mobileNav.useValue()} onOpenChange={(open) => mobileNav.set(open)}>
      {/* oxlint-disable-next-line shadcn/no-restyle -- the design system has no sheet at the left edge */}
      <DialogContent className="nav-sheet" aria-describedby={undefined}>
        <DialogTitle className="sr-only">{t("shell.menu")}</DialogTitle>
        <Button
          variant="ghost"
          icon
          onClick={() => mobileNav.set(false)}
          className="absolute top-5 right-3 z-10"
          aria-label={t("common.close")}
        >
          <XIcon aria-hidden="true" />
        </Button>
        <div
          onClickCapture={(event) => {
            if ((event.target as HTMLElement).closest("a")) mobileNav.set(false)
          }}
          className="flex min-h-0 flex-1 flex-col"
        >
          {children}
        </div>
      </DialogContent>
    </Dialog>
  )
}
