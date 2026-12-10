// The chat markdown corpus (plan Finition, D2): what a reply may hold, with
// what a reader should see, written as `semantic()` in chat-markdown.test.tsx
// prints a rendered reply. `defect` marks the cases Morgan reported.

export type CorpusCase = {
  id: string;
  markdown: string;
  /** The reading a correct renderer gives, in `semantic()` notation. */
  expect: string;
  /** One of the defects Morgan reported (plan Finition, finding 3). */
  defect?: "code-letter" | "raw-links" | "numbering";
};

const LINKS = '"links":[{"title":"Alpha","url":"https://www.example.com/a"}]';

export const CORPUS: CorpusCase[] = [
  // Morgan's defects first.
  {
    id: "letter-inline-triple-backticks",
    defect: "code-letter",
    markdown: "Voici la lettre :\n```Madame, Monsieur```\nCordialement.",
    expect: "p(Voici la lettre :/`Madame, Monsieur`/Cordialement.)",
  },
  {
    id: "letter-opener-with-text",
    defect: "code-letter",
    markdown: "```Madame,\nje vous écris.\n\nBien à vous.",
    expect: "pre{Madame, je vous écris. Bien à vous.}",
  },
  {
    id: "letter-as-document",
    defect: "code-letter",
    markdown:
      "La voici :\n\n```subrosa:document Lettre de résiliation\nMadame, Monsieur,\n\nJe vous prie de **résilier** mon abonnement.\n\nCordialement,\nMorgan\n```",
    expect:
      "p(La voici :) doc(Lettre de résiliation){p(Madame, Monsieur,) p(Je vous prie de **résilier** mon abonnement.) p(Cordialement,/Morgan)}",
  },
  {
    id: "links-json-on-fence-line",
    defect: "raw-links",
    markdown: `Sources :\n\n\`\`\`subrosa:links {"v":1,${LINKS}}\n\`\`\``,
    expect: "p(Sources :) card(Sources)",
  },
  {
    id: "links-without-version",
    defect: "raw-links",
    markdown: `\`\`\`subrosa:links\n{${LINKS}}\n\`\`\``,
    expect: "card(Sources)",
  },
  {
    id: "links-typographic-quotes",
    defect: "raw-links",
    markdown:
      "```subrosa:links\n{“v”: 1, “links”: [{“title”: “Alpha”, “url”: “https://www.example.com/a”}]}\n```",
    expect: "card(Sources)",
  },
  {
    id: "links-json-split-over-fence-line",
    defect: "raw-links",
    markdown: `\`\`\`subrosa:links {"v": 1,\n${LINKS}}\n\`\`\``,
    expect: "card(Sources)",
  },
  {
    id: "ordered-start-three",
    defect: "numbering",
    markdown: "3. Troisième\n4. Quatrième",
    expect: "ol@3[li(Troisième) li(Quatrième)]",
  },
  {
    id: "ordered-split-by-paragraph",
    defect: "numbering",
    markdown: "1. Un\n2. Deux\n\nUne remarque.\n\n3. Trois\n4. Quatre",
    expect: "ol[li(Un) li(Deux)] p(Une remarque.) ol@3[li(Trois) li(Quatre)]",
  },
  {
    id: "ordered-then-bullets",
    defect: "numbering",
    markdown: "1. Étape\n2. Étape\n- une puce\n- une autre",
    expect: "ol[li(Étape) li(Étape)] ul[li(une puce) li(une autre)]",
  },
  {
    id: "ordered-with-indented-paragraph",
    defect: "numbering",
    markdown: "1. Un\n\n   Détail du un.\n\n2. Deux",
    expect: "ol[li(p(Un) p(Détail du un.)) li(p(Deux))]",
  },
  {
    id: "ordered-with-nested-bullets",
    defect: "numbering",
    markdown: "1. Un\n   - a\n   - b\n2. Deux",
    expect: "ol[li(Un ul[li(a) li(b)]) li(Deux)]",
  },
  // Lists.
  { id: "bullets-dash", markdown: "- a\n- b", expect: "ul[li(a) li(b)]" },
  { id: "bullets-star-plus", markdown: "* a\n* b\n\n+ c", expect: "ul[li(a) li(b)] ul[li(c)]" },
  { id: "ordered-paren", markdown: "1) a\n2) b", expect: "ol[li(a) li(b)]" },
  { id: "ordered-start-zero", markdown: "0. zéro\n1. un", expect: "ol@0[li(zéro) li(un)]" },
  {
    id: "nested-three-levels",
    markdown: "- a\n  - b\n    - c",
    expect: "ul[li(a ul[li(b ul[li(c)])])]",
  },
  {
    id: "task-list",
    markdown: "- [x] fait\n- [ ] à faire",
    expect: "ul[li[x](fait) li[](à faire)]",
  },
  { id: "loose-list", markdown: "- a\n\n- b", expect: "ul[li(p(a)) li(p(b))]" },
  {
    id: "list-interrupts-paragraph",
    markdown: "Étapes :\n1. a\n2. b",
    expect: "p(Étapes :) ol[li(a) li(b)]",
  },
  {
    id: "list-item-with-code",
    markdown: "1. Lancer :\n\n   ```sh\n   pnpm dev\n   ```\n2. Ouvrir",
    expect: "ol[li(p(Lancer :) pre:sh{pnpm dev}) li(p(Ouvrir))]",
  },
  // Fences and code.
  {
    id: "fence-backticks-lang",
    markdown: "```ts\nconst a = 1;\n```",
    expect: "pre:ts{const a = 1;}",
  },
  {
    id: "fence-tildes",
    markdown: "~~~python\nprint('hi')\n~~~",
    expect: "pre:python{print('hi')}",
  },
  {
    id: "fence-four-backticks",
    markdown: "````md\n```js\nx\n```\n````",
    expect: "pre:md{```js x ```}",
  },
  { id: "fence-unclosed", markdown: "```\nreste ouvert", expect: "pre{reste ouvert}" },
  { id: "fence-empty", markdown: "Avant\n\n```\n```", expect: "p(Avant)" },
  {
    id: "indented-code",
    markdown: "Paragraphe.\n\n    code indenté",
    expect: "p(Paragraphe.) pre{code indenté}",
  },
  { id: "inline-code-backticks", markdown: "Écrire `` a`b `` ici", expect: "p(Écrire `a`b` ici)" },
  { id: "fence-info-with-meta", markdown: '```js title="a.js"\nx\n```', expect: "pre:js{x}" },
  {
    id: "letter-fence-words",
    defect: "code-letter",
    markdown: "```Lettre à Paul\nCher Paul,\n```",
    expect: "pre{Lettre à Paul Cher Paul,}",
  },
  { id: "quote-with-code", markdown: "> ```sh\n> ls\n> ```", expect: ">(pre:sh{ls})" },
  // Headings.
  {
    id: "atx-headings",
    markdown: "# Un\n## Deux\n### Trois\n#### Quatre",
    expect: "h1(Un) h2(Deux) h3(Trois) h4(Quatre)",
  },
  {
    id: "setext-heading",
    markdown: "Titre\n=====\n\nSous-titre\n---",
    expect: "h1(Titre) h2(Sous-titre)",
  },
  { id: "heading-closing-hashes", markdown: "## Titre ##", expect: "h2(Titre)" },
  { id: "not-a-heading", markdown: "#hashtag et #5", expect: "p(#hashtag et #5)" },
  // Inline.
  {
    id: "emphasis-forms",
    markdown: "*a* _b_ **c** __d__ ***e***",
    expect: "p(_a_ _b_ **c** **d** _**e**_)",
  },
  {
    id: "intraword-underscores",
    markdown: "snake_case_name et 2*3*4",
    expect: "p(snake_case_name et 2_3_4)",
  },
  { id: "strikethrough", markdown: "~~barré~~ et ~simple~", expect: "p(~~barré~~ et ~~simple~~)" },
  {
    id: "escapes",
    markdown: "\\*pas italique\\* et \\# pas titre",
    expect: "p(*pas italique* et # pas titre)",
  },
  { id: "entities", markdown: "&amp; &copy; &#233;", expect: "p(& © é)" },
  {
    id: "hard-breaks",
    markdown: "ligne un  \nligne deux\\\nligne trois",
    expect: "p(ligne un/ligne deux/ligne trois)",
  },
  { id: "soft-break", markdown: "ligne un\nligne deux", expect: "p(ligne un/ligne deux)" },
  // Links.
  {
    id: "inline-link",
    markdown: "[Sub Rosa](https://example.com/sr)",
    expect: "p([Sub Rosa](https://example.com/sr))",
  },
  {
    id: "autolink-angle",
    markdown: "<https://example.com/a>",
    expect: "p([https://example.com/a](https://example.com/a))",
  },
  {
    id: "autolink-literal",
    markdown: "Voir https://example.com/b. Merci",
    expect: "p(Voir [https://example.com/b](https://example.com/b). Merci)",
  },
  {
    id: "reference-link",
    markdown: "[doc][1]\n\n[1]: https://example.com/doc",
    expect: "p([doc](https://example.com/doc))",
  },
  { id: "unsafe-link", markdown: "[clic](javascript:alert(1))", expect: "p(clic)" },
  {
    id: "link-with-parens",
    markdown: "[wiki](https://en.wikipedia.org/wiki/A_(b))",
    expect: "p([wiki](https://en.wikipedia.org/wiki/A_(b)))",
  },
  {
    id: "image",
    markdown: "![un chat](https://example.com/chat.png)",
    expect: "p([img(un chat)](https://example.com/chat.png))",
  },
  { id: "mailto", markdown: "<mailto:a@example.com>", expect: "p(mailto:a@example.com)" },
  // Quotes.
  { id: "quote-paragraphs", markdown: "> un\n>\n> deux", expect: ">(p(un) p(deux))" },
  { id: "quote-with-list", markdown: "> - a\n> - b", expect: ">(ul[li(a) li(b)])" },
  { id: "quote-nested", markdown: "> a\n>> b", expect: ">(p(a) >(p(b)))" },
  {
    id: "quote-lazy",
    markdown: "> début\nsuite paresseuse",
    expect: ">(p(début/suite paresseuse))",
  },
  // Tables.
  {
    id: "table-align",
    markdown: "| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |",
    expect: "table(a|b^|c>;1|2^|3>)",
  },
  { id: "table-no-outer-pipes", markdown: "a | b\n--|--\n1 | 2", expect: "table(a|b;1|2)" },
  { id: "table-escaped-pipe", markdown: "| a |\n|---|\n| x \\| y |", expect: "table(a;x | y)" },
  {
    id: "table-inline",
    markdown: "| **g** | `c` |\n|---|---|\n| [l](https://example.com) | ~~d~~ |",
    expect: "table(**g**|`c`;[l](https://example.com/)|~~d~~)",
  },
  { id: "table-br", markdown: "| a |\n|---|\n| un<br>deux |", expect: "table(a;un/deux)" },
  { id: "table-short-row", markdown: "| a | b |\n|---|---|\n| 1 |", expect: "table(a|b;1|)" },
  {
    id: "table-long-row",
    markdown: "| a | b |\n|---|---|\n| 1 | 2 | 3 |",
    expect: "table(a|b;1|2)",
  },
  {
    id: "table-wide",
    markdown:
      "| Modèle | Contexte | Prix entrée | Prix sortie | Vision | Outils | Raisonnement | Notes |\n|---|---|---|---|---|---|---|---|\n| Alpha | 128k | 0,5 $ | 1,5 $ | oui | oui | non | rapide et économique pour les tâches courantes |",
    expect:
      "table(Modèle|Contexte|Prix entrée|Prix sortie|Vision|Outils|Raisonnement|Notes;Alpha|128k|0,5 $|1,5 $|oui|oui|non|rapide et économique pour les tâches courantes)",
  },
  // Breaks, HTML, footnotes.
  {
    id: "thematic-breaks",
    markdown: "a\n\n***\n\nb\n\n- - -\n\nc",
    expect: "p(a) hr p(b) hr p(c)",
  },
  {
    id: "raw-html-block",
    markdown: "<script>alert(1)</script>",
    expect: "p(<script>alert(1)</script>)",
  },
  { id: "raw-html-inline", markdown: "un <b>gras</b> brut", expect: "p(un <b>gras</b> brut)" },
  {
    id: "footnote",
    markdown: "Un fait[^1].\n\n[^1]: La source.",
    expect: "p(Un fait^1.) fn[li(p(La source.))]",
  },
  // Paths.
  {
    id: "path-in-prose",
    markdown: "Écrit dans /Users/me/Documents/rapport_final_v2.md.",
    expect: "p(Écrit dans path(/Users/me/Documents/rapport_final_v2.md).)",
  },
  {
    id: "path-in-code",
    markdown: "Ouvrir `/Users/me/out/plan.pdf`",
    expect: "p(Ouvrir path(/Users/me/out/plan.pdf))",
  },
  { id: "not-a-path", markdown: "et/ou, 90 km/h", expect: "p(et/ou, 90 km/h)" },
  // Chat blocks.
  {
    id: "links-canonical",
    markdown: `\`\`\`subrosa:links\n{"v":1,${LINKS}}\n\`\`\``,
    expect: "card(Sources)",
  },
  {
    id: "block-unknown-kind",
    markdown: '```subrosa:nope\n{"v":1}\n```',
    expect: 'pre:subrosa:nope{{"v":1}}',
  },
  {
    id: "block-wrong-version",
    markdown: `\`\`\`subrosa:links\n{"v":2,${LINKS}}\n\`\`\``,
    expect:
      'pre:subrosa:links{{"v":2,"links":[{"title":"Alpha","url":"https://www.example.com/a"}]}}',
  },
  {
    id: "document-json-body",
    markdown: '```subrosa:document\n{"title":"Mot","text":"Bonjour **toi**."}\n```',
    expect: "doc(Mot){p(Bonjour **toi**.)}",
  },
  {
    id: "document-tildes",
    markdown: "~~~subrosa:document\nUn texte.\n~~~",
    expect: "doc(Document){p(Un texte.)}",
  },
  // Everyday text.
  {
    id: "plain-unicode",
    markdown: "Café, 東京, emoji 🙂 et ½.",
    expect: "p(Café, 東京, emoji 🙂 et ½.)",
  },
  {
    id: "mixed-answer",
    markdown:
      "## Résumé\n\nTrois points :\n\n1. **Coût** : 12 €\n2. *Délai* : 3 jours\n3. Voir [la page](https://example.com)\n\n> Note : à confirmer.",
    expect:
      "h2(Résumé) p(Trois points :) ol[li(**Coût** : 12 €) li(_Délai_ : 3 jours) li(Voir [la page](https://example.com/))] >(p(Note : à confirmer.))",
  },
];
