// The one look of an action beside a section's title: quiet text that ends at the card's edge. A link
// to the rest in a row has it too.
import { createLink } from "@tanstack/react-router"
import type { ComponentProps } from "react"
import CaretRightIcon from "~icons/ph/caret-right"

import { cn } from "@/lib/utils"

// 24 px to press, in the 16 px its text takes up.
export const titleAction =
  "-my-1 flex min-h-6 shrink-0 items-center gap-1 rounded text-xs font-medium whitespace-nowrap text-secondary transition-colors hover:text-main disabled:pointer-events-none disabled:opacity-50"

/** With `more` it ends in a caret, for what opens elsewhere. */
export function TitleAction({
  more = false,
  className,
  children,
  ...props
}: ComponentProps<"button"> & { more?: boolean }) {
  return (
    <button type="button" className={cn(titleAction, className)} {...props}>
      {children}
      {more ? <MoreCaret /> : null}
    </button>
  )
}

/** A link to the page that has the rest. */
export const TitleLink = createLink(({ children, ...props }: ComponentProps<"a">) => (
  <a {...props} className={titleAction}>
    {children}
    <MoreCaret />
  </a>
))

// The drawing stops 4 px short of the icon's edge.
function MoreCaret() {
  return <CaretRightIcon className="-mx-1 size-3.5" aria-hidden="true" />
}
