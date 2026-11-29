path: src/slug.mjs
export function slugify(text) {
  const plain = text.normalize("NFD").replace(/[̀-ͯ]/g, "");
  return plain.toLowerCase().replace(/[^a-z\d]+/g, "-").replace(/^-+|-+$/g, "");
}
