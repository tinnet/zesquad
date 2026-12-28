# Changelog

What changed in each zesquad release. Versions are dates (CalVer).

## 2026.12.27

### Features

- Back up the database with `zesquad backup`, also while it runs ([d349e45](https://github.com/tinnet/zesquad/commit/d349e45c4a8aadc2f9ed6ba00ce5c5fe81fdba71))

### Fixes

- **web**: Keep the character page as wide as the phone ([4666983](https://github.com/tinnet/zesquad/commit/4666983cae6b7d3d9a6ecde0437281f3d055484f))
- **web**: Make the × that removes a tag easier to hit ([a7076b9](https://github.com/tinnet/zesquad/commit/a7076b95c70729d54cb080eef6652f800e37a3de))
- **web**: Keep webhook tokens and squad links out of the logs ([8722f72](https://github.com/tinnet/zesquad/commit/8722f72c25c95a6ba288816d31688712b801a658))
- **web**: Let nobody in with an invite link that was just reset ([48455a2](https://github.com/tinnet/zesquad/commit/48455a260be444dede135ccb3baca6504b88259b))
- **web**: Limit a character to 30 tags ([20d607e](https://github.com/tinnet/zesquad/commit/20d607eb8eee91f29586c1c0f36379071c2ed322))
- Leave invisible characters out of squad names and tags ([981c5e3](https://github.com/tinnet/zesquad/commit/981c5e3f3cdb8246bd0f8e620b7e20c2d2ae5fcf))
- **web**: Show an item's icon on its link preview again after a failed download ([4de96fa](https://github.com/tinnet/zesquad/commit/4de96faaa0c6d6410dd2c89416cd094cd9ef6a70))
- **web**: Stop other websites from logging you out or emptying your list of squads ([c680189](https://github.com/tinnet/zesquad/commit/c680189906c868dccf8334be35b8b2b1a1cc5e28))
- **web**: Slow down made-up logins before they reach battle.net ([728b3d4](https://github.com/tinnet/zesquad/commit/728b3d49f17c6f07fe5668b45d7ec335e46b9aef))
- **web**: Keep a renewed session off preview cards ([bbec55f](https://github.com/tinnet/zesquad/commit/bbec55f513eac17dd6cbe557d97aef24700f6e3a))
- **web**: Come back to your account after logging in from an ended session ([1259605](https://github.com/tinnet/zesquad/commit/1259605d47aa9a35d1ae19b6b428e61cd89fab25))
- **web**: Offer the login on error pages, and keep your theme there ([12237cb](https://github.com/tinnet/zesquad/commit/12237cb60e016057e50cdd04bdefa7407c17c1c3))
- **db**: Keep everything in the database file when the server stops ([1397826](https://github.com/tinnet/zesquad/commit/13978268058a1a328b7d7b4cdefda4de804f5bc1))
- **db**: Move the last changes over even if a connection is still open ([4ef8c18](https://github.com/tinnet/zesquad/commit/4ef8c18f9845c3b17bfe89dfa5805a90be6353cc))
- Notice an unreadable database and restart lookups that crashed ([8a7a05e](https://github.com/tinnet/zesquad/commit/8a7a05e9fa69902414b6a0a0a5c5fd31255391da))
- Keep auction sales right when a dump comes late or empty ([e8861e8](https://github.com/tinnet/zesquad/commit/e8861e859a791ef829b40ac0226ed79308c5abf6))
- **web**: Keep days-old offers off the auction overview and rank it in time ([4a7aa6e](https://github.com/tinnet/zesquad/commit/4a7aa6e5102176d9bce7b5d15eadf5467e530d45))
- **web**: Show the price a craft's profit comes from ([b0cceb9](https://github.com/tinnet/zesquad/commit/b0cceb92bada1b5cc34ed42fbd1b673260c9dfb5))
- **web**: Say an unsold item has no wait, not "about inf days" ([f13b404](https://github.com/tinnet/zesquad/commit/f13b40494847dfd583c7cec8c76794a4dbdec748))
- **web**: Compare a price's change only with one from about that long ago ([20e9fe6](https://github.com/tinnet/zesquad/commit/20e9fe66e5b9b28490c659873d95d63cdc9abf38))
- **web**: Count the sale that sold an item out in its daily chart ([859a81f](https://github.com/tinnet/zesquad/commit/859a81fdf846fd6a2a38956641262cadfa6dc3ef))
- **web**: Say so when a change fails, and send a form only once ([d0b30e0](https://github.com/tinnet/zesquad/commit/d0b30e076b6e7ffbaa3cc68e780ce03b747bc8a1))
- **web**: Keep what you're doing on a squad page while it updates ([7799c3d](https://github.com/tinnet/zesquad/commit/7799c3d2f86cf93b00032acf4a1d6562ee098013))
- **web**: Leave the keyboard where it was after a change ([9a7fd48](https://github.com/tinnet/zesquad/commit/9a7fd48c1cb99fbcfb3a861cff2f88a77a276fe3))
- **web**: Go to the error when a discord webhook isn't taken ([cc8a9d8](https://github.com/tinnet/zesquad/commit/cc8a9d8ca1ace1a33238b4a7be4b26de1337b5bb))
- **web**: Keep the search box filled on the way back ([1cb2339](https://github.com/tinnet/zesquad/commit/1cb23392a9ef8252b32433e16f28cc4f4f918a10))
- **armory**: Keep a character's and a guild's data when the Armory answers 404 ([5e59629](https://github.com/tinnet/zesquad/commit/5e59629d32b7e5b276321a591098bb14ae534ea5))
- **armory**: Look characters and guilds up again soon after Battle.net asks to wait ([c11c07d](https://github.com/tinnet/zesquad/commit/c11c07dc28f866368a52614b31f2cf5008948dd0))
- **web**: Say how old a character's details are, not when they were last asked for ([fd67f8d](https://github.com/tinnet/zesquad/commit/fd67f8d66c4f3988607ba775791de6b1376a81c9))
- Start fresh when a character is added again after a long break ([3ef91f8](https://github.com/tinnet/zesquad/commit/3ef91f8cfe3e8cc05f2eac941a75b2a9ce64a6c8))
- Show the newest details when two lookups land in the same second ([29fca79](https://github.com/tinnet/zesquad/commit/29fca79e8f6d8800dc967b5c38a0f217bbf69507))
- **web**: Tell the whole story on the privacy page ([3e423b4](https://github.com/tinnet/zesquad/commit/3e423b497606bcb1df4bc0fc083004389c0abbcc))
- **armory**: Delete a character's data 30 days after the last answer ([1ca33e3](https://github.com/tinnet/zesquad/commit/1ca33e30c804255493e4718504b606194bfc0cb0))

### Performance

- **web**: Show item pages and search results faster ([225f5e5](https://github.com/tinnet/zesquad/commit/225f5e51991382839cd8d11801af5c8f0a1d4174))

### Documentation

- Leave the paragraph on limits as it was ([4b259c9](https://github.com/tinnet/zesquad/commit/4b259c995aa5404d6d3dfb8633197a74dc248384))
- Say what Back does with a search next to the other scripts ([dbb23cb](https://github.com/tinnet/zesquad/commit/dbb23cbdab80ed36162139545908425348df794a))

## 2026.12.21

### Features

- **web**: Show item tooltips with stats, enchants and set bonuses on the character page ([e2dcb7d](https://github.com/tinnet/zesquad/commit/e2dcb7de9d08b9a265d3900320cffd25777ccc4a))
- **web**: List the talents a character took, with their descriptions ([a8e541f](https://github.com/tinnet/zesquad/commit/a8e541f21b88d7c467dc0c966891cdc644c1697c))

## 2026.12.11

### Features

- **web**: Price flasks, potions and elixirs on a Potions page ([18230f9](https://github.com/tinnet/zesquad/commit/18230f98811b6aefc68808ad49b8065a5a9a9dad))

### Fixes

- **web**: Show the silver left over when a Favor pays back more than it costs ([df78880](https://github.com/tinnet/zesquad/commit/df78880a11226aaacc6ca89a4b4a9e899c078c66))

## 2026.12.08.5

### Features

- **web**: Sort the Waylaid table by any price or by crate ([a7b6771](https://github.com/tinnet/zesquad/commit/a7b6771283d82b7d50829d772c98100ae86b22da))

## 2026.12.08.4

### Fixes

- **web**: Drop the Waylaid page's instead-of-selling column ([1322d7c](https://github.com/tinnet/zesquad/commit/1322d7c089805f9fdec1cdac9c6cc671091461f5))
- **web**: Treat the Artisan crates' Favor as known on the Waylaid page ([279365a](https://github.com/tinnet/zesquad/commit/279365ac125c459051f8cf8b776242be1bc94e56))

### Documentation

- Cite Wowhead's sealed crate Favor for the Waylaid page ([bee3385](https://github.com/tinnet/zesquad/commit/bee338583bf68d90923d681da94a65d85bf4e744))

## 2026.12.08.3

### Features

- **web**: Add a Waylaid crates page with what a Merchant's Favor costs ([a6d6cc9](https://github.com/tinnet/zesquad/commit/a6d6cc99423e35d624706ffcea46616c21403ed9))

### Fixes

- **web**: Say what "your own" means on the cooldowns and processing pages ([4f6c8fa](https://github.com/tinnet/zesquad/commit/4f6c8faca722929bf990c2fb229a918262638200))

## 2026.12.08.2

### Features

- **web**: Give the auction pages their own link previews ([a335184](https://github.com/tinnet/zesquad/commit/a33518482863a029c1c8ba8de8f14a5f5b938c83))
- **web**: Show the overview's cooldown crafts in your own house ([da7fd24](https://github.com/tinnet/zesquad/commit/da7fd249012c6d39ed847a8688c3702fcfce2383))

## 2026.12.08.1

### Fixes

- **web**: Price crafts the same everywhere, from what's on sale ([ea01da7](https://github.com/tinnet/zesquad/commit/ea01da73f94d35e5213ed10523ee1cc279816247))

## 2026.12.08

### Features

- **web**: Add cooldown, processing and material auction pages ([2bd5903](https://github.com/tinnet/zesquad/commit/2bd590365625d2783dce7d82492724cfd0fde0d8))
- **web**: Show the auction subpages one house at a time ([14b3ba0](https://github.com/tinnet/zesquad/commit/14b3ba00c7f7feb81ce6dbbfd9f85b939a202d2b))
- **web**: Sort material pages by where things come from, and by price ([0cb3422](https://github.com/tinnet/zesquad/commit/0cb342235232f801b6051dc181bf1c8c6e389d3b))

### Fixes

- **web**: Stop showing backslashes before dashes in discord posts (#5) ([e71aaaa](https://github.com/tinnet/zesquad/commit/e71aaaac2b1a02c75865a17ac581f4af1d70ed86))

### Documentation

- Say where random suffixes are in auction dumps ([87723a0](https://github.com/tinnet/zesquad/commit/87723a055eab666cb5cbbec28d4a3983c5ec5090))
- Tighten the auction pages' wording ([e7cefde](https://github.com/tinnet/zesquad/commit/e7cefde638dc6d31ae4d3aab9a771cd44e704e45))

## 2026.12.04.3

### Features

- **web**: Group gold amounts in thousands ([9d19a7c](https://github.com/tinnet/zesquad/commit/9d19a7cfd98347634c8df3dee90ca78acd3b41c4))
- **web**: Filter a guild's roster by level and rank ([497a57c](https://github.com/tinnet/zesquad/commit/497a57cf5e41bf73b7a54a0fc9f2ee468b6e208d))
- **web**: Count a guild's level 60 and levelling members ([2d58577](https://github.com/tinnet/zesquad/commit/2d58577bf45b0e638f62486df27d7856f66fe83a))
- **web**: Filter a guild's roster by a member's class from their row ([4f71045](https://github.com/tinnet/zesquad/commit/4f71045c254c8ffb3754e761f6508316c9c69a2e))
- **web**: Update a guild's roster in place and dim it while it loads ([b6fb8c0](https://github.com/tinnet/zesquad/commit/b6fb8c0573115f90f45f7c1b248a50279cff6b2d))
- **web**: Show 100 guild members a page with page numbers to jump to ([ab814a9](https://github.com/tinnet/zesquad/commit/ab814a90eb6549e9ada98af4ec7d5c1bc00c8b4a))
- **web**: Show a guild's name, members and classes in its link previews ([ce0a6b7](https://github.com/tinnet/zesquad/commit/ce0a6b77d4d2db4d396ac81d6015fd4476f89576))

### Fixes

- **web**: Show a guild roster's sort as a segmented control ([d89a5a4](https://github.com/tinnet/zesquad/commit/d89a5a46a4a6517b332e5c403b2866e9a1df074e))
- **web**: Say what a guild search found nobody for, and how to widen it ([db19d3d](https://github.com/tinnet/zesquad/commit/db19d3dac2b2d21cc45294de14eefeb8588ef91d))
- **web**: Show priests in a cool silver, not the grey of no class ([3366735](https://github.com/tinnet/zesquad/commit/33667355a5aec5e5e0670c19f1ca3fdc918fdff1))
- **web**: Fit a guild's roster on a phone without scrolling sideways ([ab8e883](https://github.com/tinnet/zesquad/commit/ab8e883e2d2c5713eb833c905b7970fea8a22772))
- **web**: Title a guild being looked up from its link, and say where else to look ([b3adccc](https://github.com/tinnet/zesquad/commit/b3adccc6d9923a1bc3f3881c8b2ab1ab15912d93))

## 2026.12.04.2

### Features

- **web**: Show what to list an item at first, on wider auction pages ([088f0ea](https://github.com/tinnet/zesquad/commit/088f0eaf0e191f78f366301e7b1ca60956c1f954))
- **web**: Say why a listing price is left out ([0f2eba7](https://github.com/tinnet/zesquad/commit/0f2eba78d5c87a42092fcbf4fce43c3787e2025a))
- **web**: Explain gear's listing panel instead of leaving it out ([49f1c93](https://github.com/tinnet/zesquad/commit/49f1c93146692550679db6b97d1bf5d0919f8279))
- **web**: Offer a shorter search when nothing is found ([d610772](https://github.com/tinnet/zesquad/commit/d610772e4a7910374f2a93ff8867eecd291e94e3))
- **web**: Say how to read each auction chart and fold how it's worked out ([9de6213](https://github.com/tinnet/zesquad/commit/9de62132f5ae27a6d2e19830e8b76e342144bb6d))
- **web**: Show each auction chart's figures as a table ([d02b6fb](https://github.com/tinnet/zesquad/commit/d02b6fb5c5d772b9d0f675588325e20f51c83768))
- **web**: Say how fresh the market overview is and show more of a list ([5146384](https://github.com/tinnet/zesquad/commit/5146384f799dbf42c1d5d687140b0e39992a4a56))
- **web**: Lead an auction search with the houses you were looking at ([3a3fd73](https://github.com/tinnet/zesquad/commit/3a3fd734812072176bad87f437a4132cd73cb371))

### Fixes

- **web**: Stop outliers leading the auction overview lists ([7670bcd](https://github.com/tinnet/zesquad/commit/7670bcd387dc55dd52439e1fb17d237ea9ffcf60))
- **web**: Don't draw an item's thin market with confidence ([80aca82](https://github.com/tinnet/zesquad/commit/80aca8229875784de304663fdc04adc91c43e688))
- **web**: Say the rising and falling hint once, above both lists ([a91b942](https://github.com/tinnet/zesquad/commit/a91b942e2380e2da355ceaddfd4adf3552bbfc41))
- **web**: Keep the heading and crumbs right when searching from an item ([6d2a368](https://github.com/tinnet/zesquad/commit/6d2a368000677531874304e67a6f305af84992c0))
- **web**: Stop the auction pages scrolling sideways on a phone ([d8400de](https://github.com/tinnet/zesquad/commit/d8400de6d13832fe9e5a4058caf45406e983026e))
- **web**: Keep a move's change in view on a phone ([2ce196b](https://github.com/tinnet/zesquad/commit/2ce196b7e659b43547654fc4a64b2c1792cc5559))
- **web**: Break an item's figures where they read ([b21e82a](https://github.com/tinnet/zesquad/commit/b21e82a16b54d1512d9e17c37f0c1bf5724085ca))
- **web**: Read a price change as a percentage ([cef95b3](https://github.com/tinnet/zesquad/commit/cef95b3b059d05502bf9fe6ab34b9a1c814d74a2))
- **web**: Say which faction is cheaper in faction gaps ([9effe9a](https://github.com/tinnet/zesquad/commit/9effe9ab5bc657cfe2fc2523fb8cd59c515927b6))
- **web**: Call the median the typical price, and say why a change is missing ([1586495](https://github.com/tinnet/zesquad/commit/1586495bd61adf54b595e56c7a111ea7a3f46f5e))
- **web**: Tell gold, silver and copper apart without their colour ([524ab12](https://github.com/tinnet/zesquad/commit/524ab12c14f2022a449d68effc8b28ad84e3e3ff))
- **web**: Dim what an auction filter or search will replace while it loads ([85abd46](https://github.com/tinnet/zesquad/commit/85abd463c62d1b197b552e5f6eb6131f8f7e1549))
- **web**: Keep the auction charts' labels readable on a phone ([2054592](https://github.com/tinnet/zesquad/commit/20545929935f8eda0d1e95c1683c98d78793c735))
- **web**: Show a time-of-day heatmap's weak cells in the dark theme ([c01f556](https://github.com/tinnet/zesquad/commit/c01f556bf1f72511b8d1017c5a33ece9626566ee))
- **web**: Fit an item's houses and listings on a phone without scrolling ([ddad242](https://github.com/tinnet/zesquad/commit/ddad24287a093c5ebc988615381f77cec3e30df7))
- **web**: Put a search's regions a heading level under it from an item ([a17a772](https://github.com/tinnet/zesquad/commit/a17a772c01418e0ffe3cff7a69dee3399be3e492))

## 2026.12.04.1

### Features

- **web**: Pick a light or dark theme in the header ([e15e0db](https://github.com/tinnet/zesquad/commit/e15e0db524f8f062fc37da876dae9c32520811c4))

## 2026.12.04

### Features

- **web**: Show the character render large behind the gear (#4) ([64424ac](https://github.com/tinnet/zesquad/commit/64424ace48e798eef5da7ab01f2a55277ee9f994))

## 2026.12.02.3

### Features

- **web**: Say how fresh each character on a squad is ([10e9c95](https://github.com/tinnet/zesquad/commit/10e9c9594c2cc0424264cfa06d8d1f3bc4462807))
- **web**: Put a squad's characters before its share link and add form ([2cc45ab](https://github.com/tinnet/zesquad/commit/2cc45ab3100de3e9bd903cab484bf79a0a5b7fa7))

### Fixes

- **web**: Show a hunter's pets on its character page ([6c5ed65](https://github.com/tinnet/zesquad/commit/6c5ed65cd457d8fcfdc7bbbb6fb050f7135d67bd))
- **web**: Keep a character's Details open while the squad updates ([c03528c](https://github.com/tinnet/zesquad/commit/c03528c6c68cbc2e1c41a499943e8f1242d216e0))
- **web**: Explain a bad tag on its row, and let a misspelled name be fixed ([8939d59](https://github.com/tinnet/zesquad/commit/8939d596505a9b388d80abb8674824e21b0de050))
- **web**: Clearer squad forms: errors by their field, buttons off while sending ([2e2b76e](https://github.com/tinnet/zesquad/commit/2e2b76e0986cdbacca5fbda290d96d02a233a650))
- **web**: Character page details: copy link, empty slots on phones, history by day ([ecec20b](https://github.com/tinnet/zesquad/commit/ecec20b71a74d47fa374bd37e0f7f619ba8a19f4))

## 2026.12.02.2

### Features

- **web**: Open a character's looks bigger, and step through them ([51a4257](https://github.com/tinnet/zesquad/commit/51a4257190c4ad9f8a84e36e95a85228072439fa))

## 2026.12.02.1

### Features

- **web**: Open a character's page on what changed since the squad added them ([881a94b](https://github.com/tinnet/zesquad/commit/881a94b6bbadf3d5747b137ea8fc3a9bc7fa0715))

### Fixes

- **web**: List characters the Armory doesn't know yet last ([6527509](https://github.com/tinnet/zesquad/commit/6527509af279105877d86e598d09cc243b73d2af))

## 2026.12.02

### Features

- **web**: Show a squad as one compact row per character ([41342ee](https://github.com/tinnet/zesquad/commit/41342ee5ebf31616cb0fa80dca11a642bffe6339))

### Fixes

- **web**: Keep a tag's first spelling across the squad ([1e02822](https://github.com/tinnet/zesquad/commit/1e02822f2b03e166593deffcf713037a2d802e9c))

### Documentation

- Rename design.md to architecture.md ([291c051](https://github.com/tinnet/zesquad/commit/291c05129dea6abe9e125f3791971efc3c7e9f7b))
- Add a product brief for design work ([01fa696](https://github.com/tinnet/zesquad/commit/01fa696faaf1f1d0fa6992d7ced332da34f72d6f))

## 2026.12.01.10

### Fixes

- **web**: Draw every character the same size on their card ([ffe72db](https://github.com/tinnet/zesquad/commit/ffe72db090694bf9ddb06d524abeefe444dca942))

## 2026.12.01.9

### Features

- **web**: Show a character's picture and details when their page is shared ([59c4c75](https://github.com/tinnet/zesquad/commit/59c4c75bee07607308af07b2ba0bc29ee3bd1163))

### Fixes

- **db**: Trace condensing auction days again ([6486d6f](https://github.com/tinnet/zesquad/commit/6486d6f018ab6b0ce977d98f5765e5c6ac429729))
- **db**: Trace the vendor price lookup in item pages ([0531105](https://github.com/tinnet/zesquad/commit/0531105561733daacab8e90069170d62a9888c6e))
- **core**: Price crafts at absurd prices without overflowing ([d33e04d](https://github.com/tinnet/zesquad/commit/d33e04d18993d92f724a0e414baf9ccb9eb84084))
- **web**: Weigh a vendor's price against a sale after the house's cut ([1af6f35](https://github.com/tinnet/zesquad/commit/1af6f35205fc0953934c5137f648972893247857))
- **web**: Suggest no listing price when everything is dearer than buyers pay ([2029195](https://github.com/tinnet/zesquad/commit/20291959ac636c064883477146814f6a76817645))
- **web**: Leave the listing panel out for gear ([94b7ccc](https://github.com/tinnet/zesquad/commit/94b7ccc68721bc6565a2201155471a72f1b6c02a))

### Performance

- **web**: Decode a house's listings off the threads serving pages ([c87290d](https://github.com/tinnet/zesquad/commit/c87290d538be68c792c22e4500857bcbad0b0d27))
- **web**: Query four houses at a time for the auctions page ([19fb95c](https://github.com/tinnet/zesquad/commit/19fb95c09525ccca03b5ddd0815043448b7ee47d))

### Documentation

- Say the listing panel weighs the cut against a vendor's price ([d22e9bf](https://github.com/tinnet/zesquad/commit/d22e9bfd2560232aa91df9910ecf5c92a5a3e277))

## 2026.12.01.8

### Features

- **web**: Show a picture when a link is shared ([1a972b4](https://github.com/tinnet/zesquad/commit/1a972b44dad55d5666aac1a4fd2044011b088d39))

## 2026.12.01.7

### Fixes

- **core**: Say "±0%" for a price that barely moved ([b795407](https://github.com/tinnet/zesquad/commit/b7954073b8652bb451dc5051681fbcce5377ca94))
- **web**: Line the squad lists up with the search box ([44e2fc3](https://github.com/tinnet/zesquad/commit/44e2fc3ace256902c04113cb83a391e760822f31))
- **web**: Keep the charts' first and last time labels inside them ([bd51c55](https://github.com/tinnet/zesquad/commit/bd51c5557d0be273a5b7ece77036aa7892c58ba4))

## 2026.12.01.6

### Features

- **web**: Stop showing item levels ([bc2499d](https://github.com/tinnet/zesquad/commit/bc2499dbf882ae3eb279cd9bc71a06a3eabcfc5f))

## 2026.12.01.5

### Features

- **web**: Sort squads by level unless asked otherwise ([d724434](https://github.com/tinnet/zesquad/commit/d72443491b69a20e4ba3e99ebfbda661d441b83c))
- **web**: Open an item from the overview on what its row was about ([b5f5d9b](https://github.com/tinnet/zesquad/commit/b5f5d9b32cea71295d5bed85442e3b47cce24b63))

### Fixes

- **web**: Put the item page's search box above the item ([fcb7a48](https://github.com/tinnet/zesquad/commit/fcb7a4887854c2f720f44d8558895a3d27f8d882))

### Documentation

- Note item levels are still missing a week on ([5d2f5aa](https://github.com/tinnet/zesquad/commit/5d2f5aa28c017c9b3d997c0bb3900104b192f416))

## 2026.12.01.4

### Features

- **web**: Search items from an item's page ([8d03ecc](https://github.com/tinnet/zesquad/commit/8d03ecce75b799c0e4d7366c81b64a8700258b83))
- **web**: Give squads their own page and the front page the whole site ([c328041](https://github.com/tinnet/zesquad/commit/c3280418219b06dcc63e1ca337c560b7b3321882))

### Fixes

- **core**: Show a lone step before the ladder's first pick ([44c9d7e](https://github.com/tinnet/zesquad/commit/44c9d7ebb8698366fdd8cea381ef7c5df11673f7))

## 2026.12.01.3

### Features

- **web**: Say when an item's latest price was taken ([ef149bd](https://github.com/tinnet/zesquad/commit/ef149bd6570ea01558d5a9935b89ac056e93f9f7))

## 2026.12.01.2

### Features

- **web**: Show listing picks far up the ladder, skipping the steps between ([fad1420](https://github.com/tinnet/zesquad/commit/fad1420611d8394aa984186a0b2abc47e384c559))
- **web**: Put an item's price and time of day charts first ([fd1e7e7](https://github.com/tinnet/zesquad/commit/fd1e7e70224e8098a108c60e1a8d0e1f043edeba))

## 2026.12.01.1

### Performance

- Search auction prices with one query per house instead of two ([d7abf79](https://github.com/tinnet/zesquad/commit/d7abf793d1cb0f913bef202782888f6f19f5df09))

## 2026.12.01

### Features

- **web**: Show what crafting cerulean dye, arcanite and mooncloth makes ([60ebc76](https://github.com/tinnet/zesquad/commit/60ebc76684b5b85b876a6e0b3ebc417a5b963d04))

## 2026.11.30.6

### Features

- Trace each database call inside requests and background work ([ec8d292](https://github.com/tinnet/zesquad/commit/ec8d292ca0ea919b943f66104326213497a8af09))

### Performance

- Load the auctions page's houses at the same time ([058b71c](https://github.com/tinnet/zesquad/commit/058b71c4b7865ceaca72abca1256174471e5788b))

## 2026.11.30.5

### Features

- Trace background sync work as well as requests ([af8d695](https://github.com/tinnet/zesquad/commit/af8d695c175bfc41a608395f836edaeec8866df7))

## 2026.11.30.4

### Features

- Send traces to honeycomb or another opentelemetry collector ([dbc601a](https://github.com/tinnet/zesquad/commit/dbc601a70510dc9be5a9b0d455754f28d7643a78))

## 2026.11.30.3

### Performance

- Log slow queries, slow responses and auction re-ranks ([2abea5e](https://github.com/tinnet/zesquad/commit/2abea5e9a16aed4252500d1cdd55e7cd878953de))

## 2026.11.30.2

### Features

- **web**: Suggest matching a price rather than undercutting it ([0e9ee0c](https://github.com/tinnet/zesquad/commit/0e9ee0c3141110458f6db7382f7b67da34186ce2))

### Fixes

- Tell more cancelled auctions from sales, as forever sells newest first ([51f3cc9](https://github.com/tinnet/zesquad/commit/51f3cc9b097337530406033c3d686e375b398bc0))

## 2026.11.30.1

### Features

- **web**: Suggest fast, typical and patient prices to list an item at ([8eac2d8](https://github.com/tinnet/zesquad/commit/8eac2d8fb4d93c909982f6fa5b37aae002ce7111))

### Fixes

- Stop counting cancelled commodity auctions as sales ([7af0e8a](https://github.com/tinnet/zesquad/commit/7af0e8a186336a374113587ef719ef81c831e59c))

## 2026.11.30

### Features

- **web**: Show an item's price and sales by hour of the day ([f90342e](https://github.com/tinnet/zesquad/commit/f90342e2079031403e501b8558ebc8a6a7f4915d))
- Keep two weeks of hourly auction snapshots ([fa89f0a](https://github.com/tinnet/zesquad/commit/fa89f0a4c106b71409bc065fa9ea8214d242e763))
- **web**: Read an item's hours of the day on the visitor's own clock ([8ecbce6](https://github.com/tinnet/zesquad/commit/8ecbce6e1047225998ebd4f2b7065ad88c0643bb))

### Fixes

- **web**: Read an item's hours of the day more accurately ([70537a1](https://github.com/tinnet/zesquad/commit/70537a1813e2f249ffa38ddb0a0f5048b7035beb))

## 2026.11.29.4

### Fixes

- Wait for blizzard to redraw a render and update the cards ([e6b8f6e](https://github.com/tinnet/zesquad/commit/e6b8f6e3dc9a43e9249e9cf0c93b68f953571a74))

## 2026.11.29.3

### Features

- **web**: Give every auction item a page with price candles ([eed2b6e](https://github.com/tinnet/zesquad/commit/eed2b6e71ced29908f815d672947d1270a4470ec))
- **web**: Show units on sale and older days' wicks on an item's chart ([b57f60c](https://github.com/tinnet/zesquad/commit/b57f60c9ec38637e72bd16091f6690ad400ca30e))

## 2026.11.29.2

### Fixes

- Show a squad only its own part of a character's story ([7bb3412](https://github.com/tinnet/zesquad/commit/7bb34128e0f450060168f75819af5eab58a4d9d1))

## 2026.11.29.1

### Features

- Keep every look of a character's armory render ([63afc05](https://github.com/tinnet/zesquad/commit/63afc05c1a51fd84d67a590efb8ec74fbdd7e732))
- Link gear to wowhead in discord cards and on the roster ([8de88e3](https://github.com/tinnet/zesquad/commit/8de88e3ae73359f9d192f182e555926f96384c37))
- Give every character a page in its squad ([23f5be7](https://github.com/tinnet/zesquad/commit/23f5be7d039b73ed8acc8312aaa37874a7d96d08))

## 2026.11.29

### Features

- Post profession ranks and mastery to discord ([8e99328](https://github.com/tinnet/zesquad/commit/8e99328b096abc63deebbc8d102e457059458cc8))

## 2026.11.28.1

### Features

- Show the character cropped in the corner of discord cards ([c933fe7](https://github.com/tinnet/zesquad/commit/c933fe74cb2851ae5e6475547d70ec8d3879b038))

## 2026.11.28

### Features

- **db**: Keep every version of a character's armory data ([1c5e422](https://github.com/tinnet/zesquad/commit/1c5e42275a7691e9d6a964cce1006648936ddf2f))
- Post level-ups and new max-level gear to discord as cards ([4a56bc8](https://github.com/tinnet/zesquad/commit/4a56bc852ba0fa888bae0cbdcee60cf46a38ea90))
- Post joins to discord as cards once the armory knows the character ([27556fc](https://github.com/tinnet/zesquad/commit/27556fcf828820edd4458e82ae55dd3211d9155b))

## 2026.11.27.1

### Fixes

- **web**: Fit the cooldown crafts box without scrolling sideways ([2d889f7](https://github.com/tinnet/zesquad/commit/2d889f716aa7038c5e028567120317d640b03b09))

## 2026.11.27

### Features

- **web**: Show what cooldown crafts make on the auction overview ([0684007](https://github.com/tinnet/zesquad/commit/0684007bfc58da53c432c899ab094ce7e18dce79))

## 2026.11.26

### Features

- **web**: Link each character card to its page on Blizzard's Armory ([4ce6c5c](https://github.com/tinnet/zesquad/commit/4ce6c5cd9674790e11c91fe6ab61b5cd59ada10f))

## 2026.11.25.12

### Features

- **web**: Break item level ties by level when sorting the roster ([4931c1b](https://github.com/tinnet/zesquad/commit/4931c1b3774d9065212e4b301739af6cf5800ff2))

### Documentation

- Note that recently saved characters have no item level ([1fe72e0](https://github.com/tinnet/zesquad/commit/1fe72e05269196141a32dfc637b9e8cfd4e2e890))

## 2026.11.25.11

### Features

- **web**: Filter the auction overview by faction and ruleset ([1bc196a](https://github.com/tinnet/zesquad/commit/1bc196a3194bd3817cbde4d7878b24de88e7a9ae))

## 2026.11.25.10

### Features

- **web**: Estimate how many of an item sell a day ([1610cb1](https://github.com/tinnet/zesquad/commit/1610cb11a0bca613b0614f303a77ac59db05425a))

## 2026.11.25.9

### Performance

- **web**: Load the auction overview from a stored ranking ([1321242](https://github.com/tinnet/zesquad/commit/13212427a8dc9090443868fdcbe733fd058c4708))

## 2026.11.25.8

### Features

- **web**: Fold how auction prices are collected away by default ([5f7e601](https://github.com/tinnet/zesquad/commit/5f7e601bcc5911f0f42eba53bd186034f70eef69))

## 2026.11.25.7

### Performance

- **web**: Speed up the auction overview and tidy today's code ([77221d1](https://github.com/tinnet/zesquad/commit/77221d14cd45f11ff2e0b668d59a53ca1aab762f))

## 2026.11.25.6

### Features

- **web**: Show a market overview on the auction house page ([1341420](https://github.com/tinnet/zesquad/commit/1341420c091bb23a956253674f04e904e8b6b7e0))

## 2026.11.25.5

### Fixes

- **web**: Drop empty coins and fit the auction table on the page ([5102cd6](https://github.com/tinnet/zesquad/commit/5102cd633ba889fb1fed41591786a7927b3909cb))

## 2026.11.25.4

### Features

- **web**: Show what a vendor pays under each auction item ([e38a5d6](https://github.com/tinnet/zesquad/commit/e38a5d65470a828c942c79c540198c0f8775dcbf))

## 2026.11.25.3

### Features

- **web**: Show item icons on the auction house page ([ffa0f09](https://github.com/tinnet/zesquad/commit/ffa0f09ffe1ad7e862ca52eb8de0ece3581f0329))

## 2026.11.25.2

### Features

- **web**: Search items by name on the auction house page ([022d240](https://github.com/tinnet/zesquad/commit/022d240a44a734519d77053db95f073dff20ce86))

## 2026.11.25.1

### Features

- **armory**: Look up names and details of items seen at auction ([dc62932](https://github.com/tinnet/zesquad/commit/dc6293241eeacb6b3b058a79a5053b1b72160241))

### Fixes

- **armory**: Wait as long as Battle.net asks after a 429 ([cca2587](https://github.com/tinnet/zesquad/commit/cca25872f8efc55c159d3d52bdc2c5e2080c1dac))

## 2026.11.25

### Features

- **web**: Replace the Z favicon with a squad of three figures ([3cdf42e](https://github.com/tinnet/zesquad/commit/3cdf42e99d9b521d5336958ce53ddbbe802c0075))

## 2026.11.24

### Features

- Add flavour lines to Discord join and level-up messages ([5648675](https://github.com/tinnet/zesquad/commit/56486756ea0460b61a507243587fe39048d487f5))
- More variety in Discord flavour lines ([b82edcb](https://github.com/tinnet/zesquad/commit/b82edcb4ab61e0e757b33995b04e328ca1ea05c4))

## 2026.11.23.3

### Features

- **web**: Show each character's ruleset on its card ([5d9f327](https://github.com/tinnet/zesquad/commit/5d9f327afd3c28e17e2180b5683d420bfa0ea64e))

## 2026.11.23.2

### Features

- **web**: Guild pages with a searchable roster ([051cbe8](https://github.com/tinnet/zesquad/commit/051cbe8b84acffdf1ae76c76905efc1349d0a5fe))

### Documentation

- Guild rosters come whole, without paging ([23fef0f](https://github.com/tinnet/zesquad/commit/23fef0fe4810910567b9f905cf5c43814c1cc90b))

## 2026.11.23.1

### Features

- **web**: Move squad settings to their own page ([0af68fb](https://github.com/tinnet/zesquad/commit/0af68fbb03b93650c1297ff56acc912bc8cc6f3d))

## 2026.11.23

### Features

- **web**: Slow down repeated logins and changes ([72e28e3](https://github.com/tinnet/zesquad/commit/72e28e31888e6941b75b55bf058afc1488f7a032))

### Fixes

- **web**: A removed member can't rejoin with the old invite link ([6993168](https://github.com/tinnet/zesquad/commit/6993168c2b9985778aa9d27b55dc3ad15ffff78a))
- **web**: Losing the race to claim an old squad grants nothing ([f82ca99](https://github.com/tinnet/zesquad/commit/f82ca99d22efced0ab2e3274ddb572404f564b53))
- **web**: Turning logins off no longer exposes private squads ([f6672f9](https://github.com/tinnet/zesquad/commit/f6672f92ea55bd2a6008b7677d47f5b25ea6afea))

## 2026.11.22.4

### Features

- **db**: Squads have an owner and members ([2310975](https://github.com/tinnet/zesquad/commit/2310975abfefa012a7b92aad405235db748d64e2))
- **web**: Only members change a squad ([e7761c7](https://github.com/tinnet/zesquad/commit/e7761c75e3e6c9278318298501f0d70c432e96de))
- **web**: Invite friends with a link ([be1a4c8](https://github.com/tinnet/zesquad/commit/be1a4c832c47c9f76fcae6643ccba25557602120))
- **web**: Squads from before accounts go to whoever opens them first ([30296a1](https://github.com/tinnet/zesquad/commit/30296a147ed42b8fbd24d66b1b68ba92c83223f6))
- **web**: Choose who can see a squad ([7c19d90](https://github.com/tinnet/zesquad/commit/7c19d902da7778744ce61bb707673bb09ccb1c83))
- **web**: Your squads on the front page ([e6bb1fe](https://github.com/tinnet/zesquad/commit/e6bb1fe530d707682f6d577bfef108a60f29a158))
- **web**: Owners manage members and can delete a squad ([f06cc44](https://github.com/tinnet/zesquad/commit/f06cc44d6e9421e2f361a21eaac69fe2640b9646))
- **web**: Browse public squads ([1d09156](https://github.com/tinnet/zesquad/commit/1d09156812f2827a8e6e9b58604855dcb69f8cd4))

### Fixes

- **db**: Tagging a character while it's being looked up no longer fails ([6012f87](https://github.com/tinnet/zesquad/commit/6012f87cc6a2f393a988e9e3b4ebef9c2aa8f4f8))

## 2026.11.22.3

### Features

- **web**: Post new characters and level-ups to a Discord channel ([b61f6ba](https://github.com/tinnet/zesquad/commit/b61f6bac81e33fd93df2ae7a267e727aca5f5e4d))

## 2026.11.22.2

### Features

- Keep every raw auction dump, optionally in an S3 bucket ([2f0c50e](https://github.com/tinnet/zesquad/commit/2f0c50e10153ec6c501a4ba9175e0ae0c7cf78e4))

## 2026.11.22.1

### Features

- **web**: Log in with Battle.net ([4d26fe5](https://github.com/tinnet/zesquad/commit/4d26fe5ab22ff1b810ac12dd9b4de5f8434e3109))
- **web**: See and delete what zesquad keeps about you ([7f0be82](https://github.com/tinnet/zesquad/commit/7f0be8224242b3733c4653e959f86ab9ea3f88f4))

## 2026.11.22

### Features

- **web**: Sort a squad by name, level, item level or last played ([953e00f](https://github.com/tinnet/zesquad/commit/953e00f8e6bc8b0e18e667a302ac65fa238c0b95))
- **web**: Show newcomers how a squad works on the front page ([1dc61ff](https://github.com/tinnet/zesquad/commit/1dc61ff6fc14cc02a3abe940c629f47a2fb4b46f))

## 2026.11.21

### Features

- **web**: List the squads you opened on the front page ([f87e9a5](https://github.com/tinnet/zesquad/commit/f87e9a5b61462664956da43aa2a63c7d11d20e37))
- **web**: Copy a squad's link in one click ([e9c5e48](https://github.com/tinnet/zesquad/commit/e9c5e4864cd470d743d0d24e2006c859cc569cd7))
- **web**: Show the squad's name when its link is shared ([5446b85](https://github.com/tinnet/zesquad/commit/5446b85d6fceda7a68ef1f083cd577c2b0a411c5))

## 2026.11.20.3

### Performance

- **armory**: Ask Battle.net whether auction dumps changed before downloading them ([16bd049](https://github.com/tinnet/zesquad/commit/16bd0498317537b85f09bbdb581764f27eb8fda5))

## 2026.11.20.2

### Features

- **web**: Show auction prices with coins and a line of the last week ([036b619](https://github.com/tinnet/zesquad/commit/036b61986b9dc03f644ba0b10d7891e4310a18f1))

## 2026.11.20.1

### Features

- **web**: Show auction house collection and leather prices ([049e1f6](https://github.com/tinnet/zesquad/commit/049e1f643c5872c89f89bbc7741798d89eee3d0b))

## 2026.11.20

### Features

- **armory**: Follow auction house prices in EU and US ([defdb82](https://github.com/tinnet/zesquad/commit/defdb82030e1b54729b583276fc047bc69eaf77d))

## 2026.11.19

### Features

- **web**: Pick a region per squad ([525e1ba](https://github.com/tinnet/zesquad/commit/525e1ba64e23065e9d3fa416ca5dea357c61ec12))

## 2026.11.18.2

### Features

- **web**: Shorter squad links without dashes ([7802995](https://github.com/tinnet/zesquad/commit/780299595fc14efeff7a101a44787de9c5705cd3))

## 2026.11.18.1

### Fixes

- Show the release version in --version, not 0.1.0 ([5786e93](https://github.com/tinnet/zesquad/commit/5786e938731ad5bedb8ed3736ea2b95cf64a38ec))

## 2026.11.18

### Features

- **core**: Parse character names, tags and Armory responses ([058e095](https://github.com/tinnet/zesquad/commit/058e095595dcd2005a26eab4ad1ffcb25611f852))
- Friend squads with Armory details for each character ([64db3f8](https://github.com/tinnet/zesquad/commit/64db3f8233a72594adcd41235ebb6b0d55ad64a6))
- Optional shared password in front of the whole site ([18e71e4](https://github.com/tinnet/zesquad/commit/18e71e413ce2c9752920c97b5d93d778c353acd2))
- **web**: Tag characters by class, spec, race, faction and professions, and colour tags ([94771aa](https://github.com/tinnet/zesquad/commit/94771aac4b362eb2ba26e07439ffd8ad85dca492))

### Fixes

- Let the container create its database on a new volume ([65a22e5](https://github.com/tinnet/zesquad/commit/65a22e5e6db956f2436e8b69841c5f30fa1111b4))
- **web**: Stop the login page redirecting to other sites ([efa833c](https://github.com/tinnet/zesquad/commit/efa833c44ddb51950d2b5f56a42a9cdc36ab4fc8))
- **web**: After logging in, return to the page you were on ([9fdf62e](https://github.com/tinnet/zesquad/commit/9fdf62e2dd679fd4df24236f254911ef34351cec))
- **web**: Keep a character's details while refreshing or on a failed lookup ([35572ba](https://github.com/tinnet/zesquad/commit/35572baa3cc8dc3af9de20bcf0c061213db3e32e))
- **web**: Stop the roster refresh wiping what you're typing ([8af8159](https://github.com/tinnet/zesquad/commit/8af815999fd06a3ea735a9196f6540c5152a1220))
- **armory**: Say so when Battle.net rejects a freshly fetched token ([816d050](https://github.com/tinnet/zesquad/commit/816d0507b6aa1535a3fafbb425b1645f432d9549))

### Performance

- **armory**: Reuse short-lived Battle.net tokens ([f9dbac6](https://github.com/tinnet/zesquad/commit/f9dbac6c61a94cd98620344189a92be2c17a6b6b))
- **db**: Parse each character's Armory documents once, not every render ([ef22c6b](https://github.com/tinnet/zesquad/commit/ef22c6b0f0f545036b5314f7b6cd1e70c74b0098))

### Documentation

- Describe what the Battle.net API offers for WoW: Forever ([6a12247](https://github.com/tinnet/zesquad/commit/6a122477d98698a035f9fa0b24b3b81fbc875d71))
- Explain running, configuring and developing squadron ([03e16cb](https://github.com/tinnet/zesquad/commit/03e16cb6eb32db8edb990b8baba7ab4b1b6635e9))
- Describe the Armory parse cache and token renewal ([dadc68d](https://github.com/tinnet/zesquad/commit/dadc68da1420a4656e7aa07bf96f9cdaa5cf32da))


