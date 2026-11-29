path: src/slug.mjs
export function slugify(text) {
  return text.replace(/[^A-Za-z\d]+/g, "-").replace(/^-+|-+$/g, "");
}
