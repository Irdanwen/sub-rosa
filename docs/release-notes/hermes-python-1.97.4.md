# Notes de version : 1.97.4, les réglages et les outils de l'assistant

Correctif de la 1.97.3. Sur le bureau (Mac et Windows), il concerne
l'assistant. Sur l'iPhone et Android, cette version apporte le correctif de
la dictée de la 1.97.3, que les téléphones n'avaient pas reçu.

## Français

**Correctif : les réglages et les outils de l'assistant fonctionnent à nouveau.**

- Activer ou couper une compétence ou un outil dans le chat ne renvoie plus
  l'erreur « the setting could not be changed ».
- Les compétences fournies avec l'assistant sont de nouveau mises à jour à
  chaque lancement.
- Les outils intégrés du chat (notes, recherche web, médias, Studio,
  navigateur, connecteurs) tournent avec le Python livré dans l'app, et non
  plus avec celui du Mac. Sur un Mac sans les outils de développement
  d'Apple, ils ne demandent plus d'installer quoi que ce soit et sont
  disponibles dès le premier lancement.
- Si une copie de l'app a perdu ces fichiers, Sub Rosa le dit et propose de
  la réinstaller, au lieu d'échouer en silence.

### Sur l'iPhone et Android

- La dictée et la transcription des notes sont de nouveau nettoyées :
  ponctuation remise et hésitations retirées. Carpe Diem ne sert plus le
  modèle qui faisait ce nettoyage (`nvidia-nemotron-3-nano-30b-a3b`) ; il
  passe désormais par `nvidia-nemotron-3-5-lightning-30b-a3b`, de la même
  famille, servi en mode privé, et moins cher. C'est le correctif publié
  sur le bureau en 1.97.3.
- Le correctif de l'assistant ci-dessus ne concerne que le bureau.

## English

**Fix: the assistant's settings and tools work again.**

- Turning a skill or a tool on or off in the chat no longer fails with "the
  setting could not be changed".
- The skills that come with the assistant are updated again at every
  launch.
- The chat's built-in tools (notes, web search, media, Studio, browser,
  connectors) run on the Python that ships inside the app, not on the Mac's
  own. On a Mac without Apple's developer tools they no longer ask to
  install anything and are there from the first launch.
- If a copy of the app has lost these files, Sub Rosa says so and asks you
  to reinstall it, instead of failing silently.

### On iPhone and Android

- Dictation and note transcription are cleaned up again: punctuation is
  back and hesitations are removed. Carpe Diem no longer serves the model
  that did this cleanup (`nvidia-nemotron-3-nano-30b-a3b`); it now uses
  `nvidia-nemotron-3-5-lightning-30b-a3b`, from the same family, served
  privately, and cheaper. This is the fix the desktop received in 1.97.3.
- The assistant fix above concerns the desktop only.
