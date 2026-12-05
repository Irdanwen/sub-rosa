path: src/slug.mjs
export function slugify(text) {
  return text.trim().toLowerCase().split(/\s+/).join("-");
}
