import EyeIcon from "~icons/ph/eye"
import EyeSlashIcon from "~icons/ph/eye-slash"

import { TitleAction } from "@/components/title-action"
import { GateTip } from "@/components/gate"
import { useT } from "@/i18n"
import { useVariables } from "@/routes/service/variable-context"
import { Section } from "@/components/section"
import { Textarea } from "@zeabur-oss/design-system/components/textarea"

/** The variables as `.env` text: the service's own to edit, the others to read. */
export function VariableText({ others }: { others: string }) {
  const t = useT()
  const { editor, multi, editable, change } = useVariables()
  const lines = editor.text.split("\n").length
  return (
    <>
      <Section title={t("vars.envGroup")}>
        <div className="flex flex-col gap-2 p-4">
          <Textarea
            ref={editor.textRef}
            mono
            aria-label={t("vars.dotenv")}
            aria-invalid={editor.blocked !== undefined}
            // The text of several containers does not say whose a line is.
            readOnly={multi || !editable || !change.open}
            rows={Math.max(6, lines + 1)}
            value={editor.text}
            onChange={(event) => editor.write(event.target.value)}
          />
          <p className="text-xs text-secondary">
            {t(multi ? "vars.dotenvMulti" : "vars.dotenvHint")}
          </p>
          {editor.rows
            .filter((row) => editor.problems.has(row.id))
            .map((row) => (
              <p key={row.id} className="text-xs text-fail-strong">
                <span className="type-mono" translate="no">
                  {row.name || "="}
                </span>{" "}
                {t(`vars.problem.${editor.problems.get(row.id) ?? "invalid"}`)}
              </p>
            ))}
        </div>
      </Section>
      {others ? (
        <Section title={t("vars.elsewhere")} action={<ShowSecrets />}>
          <pre className="overflow-x-auto p-4 type-mono text-main" translate="no">
            {others}
          </pre>
        </Section>
      ) : null}
    </>
  )
}

/** Shows or hides the values of every Secret the service reads. */
function ShowSecrets() {
  const t = useT()
  const { secrets, readSecrets } = useVariables()
  if (secrets.names.length === 0 || (secrets.locked && !secrets.anyShown)) return null
  const label = t(secrets.anyShown ? "vars.hideAll" : "vars.revealAll")
  return (
    <GateTip gate={readSecrets}>
      <TitleAction
        disabled={secrets.pending}
        onClick={secrets.anyShown ? secrets.hideAll : secrets.showAll}
      >
        {secrets.anyShown ? (
          <EyeSlashIcon aria-hidden="true" className="size-3.5" />
        ) : (
          <EyeIcon aria-hidden="true" className="size-3.5" />
        )}
        {label}
      </TitleAction>
    </GateTip>
  )
}
