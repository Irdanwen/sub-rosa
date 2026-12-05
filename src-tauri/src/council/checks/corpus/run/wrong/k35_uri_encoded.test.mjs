path: src/slug.mjs
export function slugify(text) {
  return encodeURIComponent(text.trim().toLowerCase().replace(/\s+/g, "-"));
}
