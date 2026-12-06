// The Studio's apps on the phone (ADR-0119, ADR-0170): a place of its own,
// pushed over the home, where a workflow made an app is used through its form.

import type { StudioNav } from "../../../../app/mobile/nav";
import { t } from "../../../../lib/i18n";
import { STUDIO_MEDIA_CHANGED_EVENT } from "../../../../lib/studio/creation-place";
import { useMediaCatalog } from "../../../studio/useMediaCatalog";
import { EmptyState } from "../../../ui/EmptyState";
import { Spinner } from "../../../ui/Spinner";
import { StackHeader } from "../../StackHeader";
import { StudioApps } from "./StudioApps";
import "../../../studio/stage/stage.css";
import "./studio-places.css";

export function StudioAppsScreen({ templateId, nav }: { templateId?: string; nav: StudioNav }) {
  const { catalog, error, loading, retry } = useMediaCatalog();
  return (
    <div className="mobile-screen-root mobile-studio-stage stage studio-scope">
      <StackHeader title={t("Apps")} onBack={nav.back} backLabel={t("Studio")} />
      <div className="mobile-settings-scroll">
        {error ? (
          <EmptyState
            title={t("Studio is unavailable")}
            description={t(error)}
            action={
              <button type="button" className="mobile-chip-button" onClick={retry}>
                {t("Try again")}
              </button>
            }
          />
        ) : loading || !catalog ? (
          <div className="mobile-studio-loading">
            <Spinner />
          </div>
        ) : (
          <StudioApps
            catalog={catalog}
            initialTemplateId={templateId}
            onGalleryChanged={() => window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT))}
          />
        )}
      </div>
    </div>
  );
}
