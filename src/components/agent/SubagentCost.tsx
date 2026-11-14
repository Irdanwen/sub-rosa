import { useEffect, useState } from "react";
import {
  estimateCostUsd,
  priceFor,
  type TextPrice,
  textPricing,
} from "../../lib/carpe-diem-text-pricing";
import { formatUsd } from "../../lib/code/guards";
import type { SubagentUsage } from "../../lib/hermes-control-plane";
import { intlLocale, t } from "../../lib/i18n";

/**
 * What a delegated agent spent (lot C3.3): its tokens, and their cost at its
 * model's price when the price table knows the model. An estimate, said as
 * one; nothing is guessed for a model the table does not list.
 */
export function SubagentCost({ usage }: { usage: SubagentUsage }) {
  const [prices, setPrices] = useState<TextPrice[]>([]);
  useEffect(() => {
    let live = true;
    void textPricing().then((table) => {
      if (live) setPrices(table);
    });
    return () => {
      live = false;
    };
  }, []);
  const tokens = usage.inputTokens + usage.outputTokens;
  const usd = estimateCostUsd(
    { promptTokens: usage.inputTokens, completionTokens: usage.outputTokens },
    priceFor(usage.model, prices),
  );
  const count = tokens.toLocaleString(intlLocale());
  return (
    <span className="agent-activity-subagent-cost">
      {usd === undefined
        ? t("{count} tokens", { count })
        : t("{count} tokens, about {cost}", { count, cost: formatUsd(usd) })}
    </span>
  );
}
