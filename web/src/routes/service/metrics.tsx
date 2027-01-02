import { Hint } from "@/components/bits"
import { useT } from "@/i18n"
import type { Service } from "@/model/service"
import { hasUsage } from "@/model/usage"
import { ServiceUsage } from "@/routes/service/usage"
import { Section } from "@/components/section"

export function MetricsTab({ project, service }: { project: string; service: Service }) {
  return hasUsage(service) ? (
    <ServiceUsage project={project} service={service} />
  ) : (
    <ResourcesCard service={service} />
  )
}

function cell(value?: string | null) {
  return value ? (
    <span className="font-mono">{value}</span>
  ) : (
    <span className="text-muted-foreground">—</span>
  )
}

function ResourcesCard({ service }: { service: Service }) {
  const t = useT()
  const containers = service.containers.filter((c) => !c.init)
  return (
    <Section
      title={t("resources.title")}
      action={<Hint label={t("resources.title")}>{t("resources.hint")}</Hint>}
    >
      <table className="w-full text-xs">
        <thead>
          <tr className="border-b text-left text-muted-foreground">
            <th className="px-4 py-2 font-medium">
              {containers.length > 1 ? t("resources.container") : ""}
            </th>
            <th className="px-2 py-2 font-medium">{t("resources.cpu")}</th>
            <th className="px-2 py-2 pr-4 font-medium">{t("resources.memory")}</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-rule">
          {containers.flatMap((container) =>
            (["requests", "limits"] as const).map((which) => (
              <tr key={`${container.name}/${which}`}>
                <td className="px-4 py-2 text-muted-foreground">
                  {containers.length > 1 ? (
                    <span className="mr-1.5 font-mono text-foreground" translate="no">
                      {container.name}
                    </span>
                  ) : null}
                  {t(`resources.${which}`)}
                </td>
                <td className="px-2 py-2">{cell(container.resources?.[which]?.cpu)}</td>
                <td className="px-2 py-2 pr-4">{cell(container.resources?.[which]?.memory)}</td>
              </tr>
            )),
          )}
        </tbody>
      </table>
    </Section>
  )
}
