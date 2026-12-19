import { DemoVideo } from "@/components/demo-video";
import { SectionHead } from "@/components/sections/section-head";
import { Band, Shell } from "@/components/ui";
import { getT } from "@/i18n/t";
import type { Locale } from "@/i18n/config";

/**
 * A real recording of Orbit fixing a bug in a small sample project. The video
 * carries no burned-in text, so the words around it can be translated.
 */
export async function Demo({ locale }: { locale: Locale }) {
  const t = getT(locale, "demo");

  return (
    <Shell>
      <Band id="demo" dashed className="scroll-mt-20 py-20 sm:py-28">
        <SectionHead eyebrow={t("eyebrow")} title={t("title")} copy={t("copy")} center />
        <figure className="mx-auto mt-12 max-w-[1120px]">
          <DemoVideo
            src="/demo/orbit-demo.mp4"
            poster="/demo/orbit-demo-poster.webp"
            width={1600}
            height={1004}
            label={t("label")}
          />
          <figcaption className="mt-4 text-center text-[13px] leading-[1.6] text-ink-3">
            {t("note")}
          </figcaption>
        </figure>
      </Band>
    </Shell>
  );
}
