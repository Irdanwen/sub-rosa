// Asking the Studio to open a workflow from anywhere (the gallery viewer's
// "Open the workflow that made it"). Detail: the workflow id.

export const OPEN_WORKFLOW_EVENT = "subrosa:open-workflow";

export function requestOpenWorkflow(workflowId: string): void {
  window.dispatchEvent(new CustomEvent(OPEN_WORKFLOW_EVENT, { detail: workflowId }));
}

/** Ask the Studio to start a workflow from a shipped template, from anywhere
 * that offers one (the home's mosaic). Detail: the template id. The Studio
 * opens Apps and copies it there, as the library's own cards do. */
export const OPEN_TEMPLATE_EVENT = "subrosa:open-template";

export function requestUseTemplate(templateId: string): void {
  window.dispatchEvent(new CustomEvent(OPEN_TEMPLATE_EVENT, { detail: templateId }));
}
