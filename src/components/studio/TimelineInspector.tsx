// The timeline's inspector: the montage's own format first (aspect,
// resolution, frame rate), then the selected clip. Every change goes through
// the editor's commit, so it is undone like any other.

import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import {
  type AnimatedProperty,
  type EditorClip,
  type EditorDocument,
  resizeClip,
  setKeyframe,
  valueAt,
} from "../../lib/studio/editor/document";
import { parseCube } from "../../lib/studio/editor/lut";
import {
  frameRateKey,
  MONTAGE_ASPECTS,
  MONTAGE_RESOLUTIONS,
  type MontageAspect,
  type MontageResolution,
  montageFormat,
  montageSize,
  retimeMontage,
} from "../../lib/studio/editor/montage";
import { FRAME_RATES } from "../../lib/studio/timeline/timebase";

const PROPERTY_LABELS: Record<AnimatedProperty, () => string> = {
  x: () => t("Horizontal position"),
  y: () => t("Vertical position"),
  scale: () => t("Scale"),
  rotation: () => t("Rotation"),
  opacity: () => t("Opacity"),
  volume: () => t("Volume"),
  speed: () => t("Speed"),
};

function NumberField({
  label,
  value,
  onChange,
  min,
  max,
  step = 1,
  disabled = false,
}: {
  label: string;
  value: number;
  onChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
}) {
  return (
    <label className="project-timeline-field">
      <span>{label}</span>
      <input
        type="number"
        value={Number(value.toFixed(4))}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        onChange={(event) => {
          const n = event.currentTarget.valueAsNumber;
          if (Number.isFinite(n))
            onChange(Math.max(min ?? -Infinity, Math.min(max ?? Infinity, n)));
        }}
      />
    </label>
  );
}

/** The montage's format: what the export is, before any clip. */
function MontageFormat({
  value,
  commit,
  disabled,
}: {
  value: EditorDocument;
  commit: (next: EditorDocument) => void;
  disabled: boolean;
}) {
  const format = montageFormat(value);
  const rateKey = frameRateKey(value.frameRate);
  const custom = t("Custom ({width} × {height})", { width: value.width, height: value.height });
  return (
    <fieldset className="project-timeline-format" disabled={disabled}>
      <legend>{t("Montage")}</legend>
      <label className="project-timeline-field">
        <span>{t("Format")}</span>
        <select
          value={format.aspect ?? ""}
          onChange={(event) => {
            const aspect = event.target.value as MontageAspect;
            commit({ ...value, ...montageSize(aspect, format.resolution ?? "1080p") });
          }}
        >
          {format.aspect ? null : <option value="">{custom}</option>}
          {(Object.keys(MONTAGE_ASPECTS) as MontageAspect[]).map((aspect) => (
            <option key={aspect} value={aspect}>
              {aspect}
            </option>
          ))}
        </select>
      </label>
      <label className="project-timeline-field">
        <span>{t("Resolution")}</span>
        <select
          value={format.resolution ?? ""}
          onChange={(event) => {
            const resolution = event.target.value as MontageResolution;
            commit({ ...value, ...montageSize(format.aspect ?? "16:9", resolution) });
          }}
        >
          {format.resolution ? null : <option value="">{custom}</option>}
          {(Object.keys(MONTAGE_RESOLUTIONS) as MontageResolution[]).map((resolution) => (
            <option key={resolution} value={resolution}>
              {resolution}
            </option>
          ))}
        </select>
      </label>
      <label className="project-timeline-field">
        <span>{t("Frame rate")}</span>
        <select
          value={rateKey ?? ""}
          onChange={(event) => {
            const rate = FRAME_RATES[event.target.value];
            if (rate) commit(retimeMontage(value, rate));
          }}
        >
          {rateKey ? null : <option value="">{t("Custom")}</option>}
          {Object.keys(FRAME_RATES).map((key) => (
            <option key={key} value={key}>
              {t("{rate} fps", { rate: key })}
            </option>
          ))}
        </select>
      </label>
    </fieldset>
  );
}

export function TimelineInspector({
  value,
  selected,
  locked,
  busy,
  local,
  keyframeMode,
  onKeyframeMode,
  commit,
  update,
  onSeek,
  onError,
}: {
  value: EditorDocument;
  selected?: EditorClip;
  locked: boolean;
  busy: boolean;
  /** The playhead, in the selected clip's own frames. */
  local: number;
  keyframeMode: boolean;
  onKeyframeMode: (on: boolean) => void;
  commit: (next: EditorDocument) => void;
  update: (clip: EditorClip) => void;
  onSeek: (frame: number) => void;
  onError: (message: string) => void;
}) {
  function property(key: AnimatedProperty, n: number) {
    if (!selected) return;
    update(
      keyframeMode
        ? setKeyframe(selected, key, local, n)
        : { ...selected, properties: { ...selected.properties, [key]: [{ frame: 0, value: n }] } },
    );
  }
  return (
    <aside className="project-timeline-inspector project-timeline-pane" aria-label={t("Inspector")}>
      <MontageFormat value={value} commit={commit} disabled={busy} />
      <h3>{t("Clip settings")}</h3>
      {selected ? (
        <fieldset disabled={locked || busy} className="project-timeline-inspector-fields">
          <label className="project-timeline-field">
            <span>{t("Name")}</span>
            <input
              value={selected.name}
              onChange={(event) => update({ ...selected, name: event.target.value })}
            />
          </label>
          {selected.title !== undefined && (
            <label className="project-timeline-field">
              <span>{t("Title text")}</span>
              <textarea
                value={selected.title}
                onChange={(event) => update({ ...selected, title: event.target.value })}
              />
            </label>
          )}
          <label className="project-timeline-field">
            <span>{t("Track")}</span>
            <select
              value={selected.trackId}
              onChange={(event) => update({ ...selected, trackId: event.target.value })}
            >
              {value.tracks
                .filter(
                  (track) =>
                    track.kind ===
                    value.tracks.find((track) => track.id === selected.trackId)?.kind,
                )
                .map((track) => (
                  <option key={track.id} value={track.id} disabled={track.locked}>
                    {track.name}
                  </option>
                ))}
            </select>
          </label>
          <NumberField
            label={t("Start (frames)")}
            value={selected.start}
            min={0}
            onChange={(start) => update({ ...selected, start: Math.round(start) })}
          />
          <NumberField
            label={t("Duration (frames)")}
            value={selected.duration}
            min={1}
            onChange={(duration) => commit(resizeClip(value, selected.id, duration))}
          />
          {selected.artifactId && (
            <NumberField
              label={t("Source in (frames)")}
              value={selected.sourceStart}
              min={0}
              max={selected.sourceDuration - 1}
              onChange={(sourceStart) => update({ ...selected, sourceStart })}
            />
          )}
          <details open>
            <summary>{t("Transform and sound")}</summary>
            <label className="project-timeline-check">
              <input
                type="checkbox"
                checked={keyframeMode}
                onChange={(event) => onKeyframeMode(event.target.checked)}
              />
              {t("Keyframe at playhead")}
            </label>
            <p className="project-timeline-help">
              {keyframeMode
                ? t(
                    "Changes create a keyframe at the current frame. Values interpolate between keyframes.",
                  )
                : t(
                    "Changes apply to the whole clip and replace existing keyframes for that property.",
                  )}
            </p>
            {(Object.keys(PROPERTY_LABELS) as AnimatedProperty[]).map((key) => (
              <div key={key}>
                <NumberField
                  label={PROPERTY_LABELS[key]()}
                  value={valueAt(selected.properties[key], local)}
                  min={
                    key === "speed"
                      ? 0.0625
                      : key === "scale"
                        ? 0.01
                        : key === "opacity" || key === "volume"
                          ? 0
                          : undefined
                  }
                  max={
                    key === "speed" ? 16 : key === "opacity" ? 1 : key === "volume" ? 4 : undefined
                  }
                  step={key === "rotation" || key === "x" || key === "y" ? 1 : 0.05}
                  onChange={(n) => property(key, n)}
                />
                {selected.properties[key].length > 1 && (
                  <div className="project-timeline-keyframes">
                    {selected.properties[key].map((point) => (
                      <button
                        type="button"
                        key={point.frame}
                        onClick={() => onSeek(selected.start + point.frame)}
                        title={t("Go to keyframe")}
                      >
                        {point.frame}: {Number(point.value.toFixed(2))}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            ))}
            <button
              type="button"
              onClick={() =>
                update({
                  ...selected,
                  properties: Object.fromEntries(
                    Object.entries(selected.properties).map(([key, points]) => [
                      key,
                      points.length > 1 ? points.filter((point) => point.frame !== local) : points,
                    ]),
                  ) as EditorClip["properties"],
                })
              }
            >
              {t("Remove keyframes at playhead")}
            </button>
          </details>
          <details>
            <summary>{t("Fades and crop")}</summary>
            <NumberField
              label={t("Fade in (frames)")}
              value={selected.fadeIn}
              min={0}
              max={Math.max(selected.duration, selected.fadeIn)}
              onChange={(fadeIn) =>
                update({ ...selected, fadeIn: Math.round(fadeIn), fadeInOffset: 0 })
              }
            />
            <NumberField
              label={t("Fade out (frames)")}
              value={selected.fadeOut}
              min={0}
              max={Math.max(selected.duration, selected.fadeOut)}
              onChange={(fadeOut) =>
                update({ ...selected, fadeOut: Math.round(fadeOut), fadeOutOffset: 0 })
              }
            />
            {(
              [
                { key: "left", label: t("Crop left") },
                { key: "right", label: t("Crop right") },
                { key: "top", label: t("Crop top") },
                { key: "bottom", label: t("Crop bottom") },
              ] as const
            ).map(({ key, label }) => (
              <NumberField
                key={key}
                label={label}
                value={selected.crop[key]}
                min={0}
                max={0.49}
                step={0.01}
                onChange={(n) => update({ ...selected, crop: { ...selected.crop, [key]: n } })}
              />
            ))}
          </details>
          <details>
            <summary>{t("Colour and blur")}</summary>
            {(
              [
                { key: "exposure", label: t("Exposure"), min: -5, max: 5 },
                { key: "contrast", label: t("Contrast"), min: 0, max: 3 },
                { key: "saturation", label: t("Saturation"), min: 0, max: 3 },
                { key: "temperature", label: t("Temperature"), min: -2, max: 2 },
                { key: "blur", label: t("Blur"), min: 0, max: 30 },
              ] as const
            ).map(({ key, label, min, max }) => (
              <NumberField
                key={key}
                label={label}
                value={selected.grade[key]}
                min={min}
                max={max}
                step={0.05}
                onChange={(n) => update({ ...selected, grade: { ...selected.grade, [key]: n } })}
              />
            ))}
            <label className="project-timeline-field">
              <span>{t("Import 3D LUT (.cube)")}</span>
              <input
                type="file"
                accept=".cube"
                onChange={(event) => {
                  const file = event.target.files?.[0];
                  if (file)
                    void file
                      .text()
                      .then((text) =>
                        update({
                          ...selected,
                          grade: { ...selected.grade, lut: parseCube(text, file.name) },
                        }),
                      )
                      .catch((cause) => onError(messageFromError(cause)));
                  event.target.value = "";
                }}
              />
            </label>
            {selected.grade.lut && (
              <button
                type="button"
                onClick={() =>
                  update({ ...selected, grade: { ...selected.grade, lut: undefined } })
                }
              >
                {t("Remove LUT: {name}", { name: selected.grade.lut.name })}
              </button>
            )}
          </details>
          <details>
            <summary>{t("Colour curves")}</summary>
            <p className="project-timeline-help">
              {t(
                "Set output levels for shadows, quarter tones, midtones, three-quarter tones and highlights.",
              )}
            </p>
            {(
              [
                { key: "master", label: t("Master") },
                { key: "red", label: t("Red") },
                { key: "green", label: t("Green") },
                { key: "blue", label: t("Blue") },
              ] as const
            ).map(({ key, label }) => (
              <fieldset key={key} className="project-timeline-curve">
                <legend>{label}</legend>
                {selected.grade.curves[key].map((n, i) => (
                  <input
                    key={`${key}-${["shadows", "quarter", "midtones", "threeQuarter", "highlights"][i]}`}
                    type="number"
                    min={0}
                    max={1}
                    step={0.05}
                    value={n}
                    aria-label={t("{channel} curve point {point}", {
                      channel: label,
                      point: i + 1,
                    })}
                    onChange={(event) => {
                      const n = event.target.valueAsNumber;
                      if (Number.isFinite(n))
                        update({
                          ...selected,
                          grade: {
                            ...selected.grade,
                            curves: {
                              ...selected.grade.curves,
                              [key]: selected.grade.curves[key].map((old, j) =>
                                i === j ? Math.max(0, Math.min(1, n)) : old,
                              ),
                            },
                          },
                        });
                    }}
                  />
                ))}
              </fieldset>
            ))}
          </details>
        </fieldset>
      ) : (
        <p className="project-timeline-help">
          {t("Select a clip to trim it, change its speed or adjust its picture and sound.")}
        </p>
      )}
      {locked && <p>{t("Unlock this track to edit the clip.")}</p>}
    </aside>
  );
}
