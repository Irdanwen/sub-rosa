path: src/slug.mjs
export function slugify(text) {
  return text.replace(/[^A-Za-z0-9]+/g, "-");
}
