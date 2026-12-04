# Notes de version : 1.97.3, le nettoyage de la dictée

Correctif de la 1.97.2. Il concerne la dictée et la transcription des notes,
sur Mac et sur Windows.

## Français

### Ce qui est corrigé

- Carpe Diem ne sert plus le modèle qui nettoyait la dictée
  (`nvidia-nemotron-3-nano-30b-a3b`). Depuis ce retrait, la dictée collait
  le texte brut de la transcription, sans ponctuation et sans retirer les
  hésitations, et rien ne le signalait. La transcription des notes gardait
  de même son texte brut.
- Le nettoyage passe désormais par `nvidia-nemotron-3-5-lightning-30b-a3b`,
  de la même famille, servi en mode privé comme le précédent, et moins
  cher.

### Ce qu'il faut savoir

- Rien à refaire de votre côté. Les dictées faites avant la mise à jour
  restent telles qu'elles ont été collées.
- L'application iPhone a le même défaut : cette version, réservée au
  bureau, ne la corrige pas.

## English

### Fixed

- Carpe Diem no longer serves the model that cleaned up dictation
  (`nvidia-nemotron-3-nano-30b-a3b`). Since it was withdrawn, dictation
  pasted the raw transcript, without punctuation and without removing
  hesitations, and nothing said so. Note transcription likewise kept its
  raw text.
- Cleanup now uses `nvidia-nemotron-3-5-lightning-30b-a3b`, from the same
  family, served privately like the previous one, and cheaper.

### Good to know

- Nothing to redo on your side. Dictations made before the update stay as
  they were pasted.
- The iPhone app has the same defect: this release, desktop only, does
  not fix it.
