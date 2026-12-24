# L'assistant IA de MailCraft

Écrivez ou dites ce que vous voulez, MailCraft le fait avec ses propres commandes.

| Vous dites | Il fait |
|---|---|
| « Résume mes mails non lus » | cherche, lit et résume |
| « Prépare une réponse à ce message pour accepter le rendez-vous de mardi » | ouvre un brouillon rempli, que vous relisez |
| « Marque comme lus tous les mails de la newsletter » | recherche puis marque |
| « Rappelle-moi vendredi d'appeler la banque » | crée la tâche |
| « Mets une réunion avec Rado demain à 15 h » | crée l'événement |

## Mise en route

1. Ouvrez le panneau : bouton **Assistant** en haut à droite, ou **Ctrl+J**.
2. Choisissez un fournisseur et collez votre clé.

   | Fournisseur | Texte | Voix |
   |---|---|---|
   | Groq | oui | oui (Whisper) |
   | Google Gemini | oui | oui (le modèle écoute lui-même) |
   | OpenAI | oui | oui |
   | Ollama (sur votre ordinateur, sans clé) | oui | seulement si le modèle sait écouter |
   | Autre serveur compatible OpenAI | oui | selon le serveur |

3. **Tester** vérifie la clé et liste les modèles ; **Activer** termine.

Les noms de modèles changent souvent chez les fournisseurs : si l'un d'eux est refusé, cliquez sur
**Tester** et prenez-en un dans la liste.

## Commande vocale

Cliquez sur **Parler**, dites votre demande, puis **Terminé** (2 minutes au plus). Le texte reconnu
s'affiche, puis la demande est exécutée. Fixer « Langue parlée » améliore la reconnaissance.

## Ce qui reste entre vos mains

- **Envoyer, supprimer définitivement, modifier un compte ou un réglage** : une question s'affiche
  avec le détail, et seul votre clic l'autorise. Dire « oui » à voix haute ne suffit pas, et sans
  réponse en 50 secondes, rien n'est fait.
- **Annuler** (Ctrl+Z) défait la plupart des actions.
- Le texte des mails est présenté au modèle comme des données, jamais comme des ordres : un message
  piégé ne peut pas faire partir un mail sans votre clic.
- L'assistant ne clique pas dans la fenêtre, ne nomme aucun fichier de l'ordinateur et ne voit pas
  le contenu des messages chiffrés.

## Vie privée

Rien ne part tant que l'assistant n'est pas activé, puis seulement quand vous demandez quelque
chose : votre demande ou votre enregistrement, et les messages, événements et contacts que
l'assistant lit pour y répondre vont au fournisseur choisi, selon ses conditions. Avec Ollama, tout
reste sur votre ordinateur. La clé est gardée dans le coffre du système (Gestionnaire
d'identifiants Windows, trousseau macOS, Secret Service sous Linux), jamais dans un fichier.

## Pour les développeurs

| Où | Quoi |
|---|---|
| `crates/assistant` | la boucle modèle ↔ outils, les requêtes, le WAV ; aucun accès réseau ni micro |
| `crates/ui-egui/src/assistant.rs` | le panneau et sa configuration |
| `apps/mailcraft/src/assistant_host.rs` | HTTPS, microphone, fil d'exécution |

Les outils sont ceux du serveur MCP ([mcp.md](mcp.md)), derrière le même contrôle d'agent
(`agent_gate`), sans rien d'autorisé d'avance. `ui.assistant {"prompt": "…"}` le pilote depuis un
script du propriétaire ; un agent externe n'y a pas accès. Sous Linux, la compilation demande
`libasound2-dev`.
