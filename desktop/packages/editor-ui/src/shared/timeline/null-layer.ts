/** A null, under the name the document gives it or the one the timeline does. */
export function isNullLayer(item: { type: string }): boolean {
  return item.type === 'null' || item.type === 'controller'
}
