// The shell's dialogs stay out of the first page load (scripts/ui-budget.sh). They load when the
// browser is idle, or sooner when a person points at what opens one.
import { useEffect } from "react"
import { toast } from "sonner"

import { useT } from "@/i18n"
import { store } from "@/lib/stores"

type Dialogs = Pick<typeof import("@/components/shell/dialogs"), "Dialogs" | "PlanDialogPending">

const loaded = store<Dialogs | undefined>(undefined)
let loading: Promise<void> | undefined

/** A failed load is tried again on the next call. */
function load() {
  loading ??= import("@/components/shell/dialogs").then(
    ({ Dialogs, PlanDialogPending }) => loaded.set({ Dialogs, PlanDialogPending }),
    (error: unknown) => {
      loading = undefined
      throw error
    },
  )
  return loading
}

export const preloadDialogs = () => void load().catch(() => undefined)

export const useLoadedDialogs = () => loaded.useValue()

/** The dialogs, once they are here. When one is `asked` for and they cannot load, a toast says so
 * and `close` takes the request back, so that the next press asks again. */
export function useDialogs(asked: boolean, close: () => void) {
  const t = useT()
  const dialogs = useLoadedDialogs()
  const waiting = asked && !dialogs

  useEffect(() => {
    if (!("requestIdleCallback" in window)) {
      const timer = setTimeout(preloadDialogs, 1000)
      return () => clearTimeout(timer)
    }
    const idle = requestIdleCallback(preloadDialogs, { timeout: 4000 })
    return () => cancelIdleCallback(idle)
  }, [])

  useEffect(() => {
    if (!waiting) return
    let stale = false
    load().catch(() => {
      if (stale) return
      close()
      toast.error(t("shell.openFailed"), {
        id: "dialogs",
        action: { label: t("shell.reload"), onClick: () => window.location.reload() },
      })
    })
    return () => {
      stale = true
    }
  }, [waiting, close, t])

  return dialogs
}
