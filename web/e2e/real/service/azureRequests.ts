/** A background work-item search is a read despite using POST. Keep every other request visible. */
export function isAzureWiqlRead(scope: string, request: { method: string; path: string }): boolean {
  return request.method === "POST" && request.path === `/${scope}/_apis/wit/wiql`;
}
