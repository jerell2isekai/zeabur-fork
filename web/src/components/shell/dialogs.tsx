// The dialogs the shell opens over any page, in one chunk (load-dialogs.ts).
import type { ReactNode } from "react"

import { CopyRefused } from "@/components/copy-refused"
import { CommandPalette } from "@/components/shell/command-palette"
import { PhoneMenu } from "@/components/shell/phone-menu"
import { TerminalCommandDialog } from "@/components/terminal-command"

export { PlanDialogPending } from "@/components/plan/dialog-pending"

/** `nav` is the phone menu's. */
export function Dialogs({ nav }: { nav: ReactNode }) {
  return (
    <>
      <PhoneMenu>{nav}</PhoneMenu>
      <CommandPalette />
      <CopyRefused />
      <TerminalCommandDialog />
    </>
  )
}
