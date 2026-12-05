path: src/slug.mjs
export function slugify(text) {
  return text.toLowerCase().replace(/\W+/g, "-").replace(/^-+|-+$/g, "");
}
