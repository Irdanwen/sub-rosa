path: src/slug.mjs
export function slugify(text) {
  return text.trim().toLowerCase().replace(/[^a-z\d]+/g, "-");
}
