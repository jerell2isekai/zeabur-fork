import { Select } from "@zeabur-oss/design-system/components/select"

import { localeNames, locales, useI18n } from "@/i18n"

export function LanguageSelect({ id }: { id?: string }) {
  const { t, locale, setLocale } = useI18n()
  return (
    <Select
      id={id}
      aria-label={id ? undefined : t("desktop.language")}
      items={locales.map((l) => ({ value: l, label: localeNames[l], lang: l }))}
      value={locale}
      onValueChange={setLocale}
    />
  )
}
