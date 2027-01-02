import { useEffect, type ReactNode } from "react"

import { useDialogs } from "@/components/shell/load-dialogs"
import { refusedCopy } from "@/lib/copy"
import { mobileNav, palette } from "@/lib/stores"
import { terminalCommand } from "@/lib/terminal-command"

function closeAll() {
  mobileNav.set(false)
  palette.set(false)
  refusedCopy.set(null)
  terminalCommand.set(null)
}

/** What the shell opens over any page; `nav` is the phone menu's. */
export function ShellDialogs({ nav }: { nav: ReactNode }) {
  const menu = mobileNav.useValue()
  const search = palette.useValue()
  const copy = refusedCopy.useValue() !== null
  const command = terminalCommand.useValue() !== null
  const dialogs = useDialogs(menu || search || copy || command, closeAll)

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault()
        palette.set(!palette.get())
      }
    }
    window.addEventListener("keydown", onKey)
    return () => window.removeEventListener("keydown", onKey)
  }, [])

  return dialogs ? <dialogs.Dialogs nav={nav} /> : null
}
