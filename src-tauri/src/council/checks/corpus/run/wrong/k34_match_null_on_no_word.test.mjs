path: src/slug.mjs
export function slugify(text) {
  return text.toLowerCase().match(/[a-z\d]+/g).join("-");
}
