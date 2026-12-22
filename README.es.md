<div align="center">

<img src="docs/images/hero-es.png" alt="MonitorX: el panel del Mac y el de Claude" width="760">

# MonitorX

**Cómo va tu Mac y cuánto usas Claude Code, en la barra de menús.**

[**Descargar para macOS**](https://github.com/aiuoki/MonitorX/releases/latest) · [English](README.md)

macOS 14 o posterior · Chip Apple · Español e inglés

⭐ **Si te gusta MonitorX, [deja una estrella](https://github.com/aiuoki/MonitorX).** Ayuda a que más gente la encuentre.

☕ [Invítame a un café](https://buymeacoffee.com/danielceban)

</div>

## Qué muestra

**Tu Mac**
- Memoria, CPU por núcleo, GPU, disco, red y energía, con temperaturas.
- Salud y ciclos de la batería, batería de los dispositivos Bluetooth, otros discos y datos usados hoy y este mes.
- Las apps que más consumen y un historial de 90 días minuto a minuto.
- Los picos de cualquier día, hora por hora, con las apps que los causaron.

**Claude Code**
- Cuánto has usado de los límites de 5 horas y semanal, y cuándo se reinician.
- Lo que costaría tu uso a precio de la API: por día, proyecto, modelo, tipo de trabajo y conversación.

**A tu gusto**
- Uno o varios datos en la barra de menús, cuatro estilos de rueda, o ningún icono.
- Cuatro colores y las tarjetas que quieras en el orden que quieras, con vista previa.
- ¿Solo te interesa una mitad? Desactiva la otra.

<div align="center"><img src="docs/images/customize-es.png" alt="Personalización del panel y de la barra" width="760"></div>

## Instalar

1. Descarga `MonitorX-es.dmg` de la [última versión](https://github.com/aiuoki/MonitorX/releases/latest) y ábrelo.
2. Arrastra MonitorX a Aplicaciones y ábrela desde ahí.
3. La primera vez macOS la bloquea, porque no está certificada por Apple. Ve a **Ajustes del Sistema → Privacidad y seguridad** y pulsa **Abrir igualmente**.

No hay que instalar nada más. Los porcentajes exactos de Claude necesitan [Claude Code](https://code.claude.com/docs) para la terminal, con la sesión iniciada; sin él, MonitorX muestra una estimación marcada con ≈.

Las versiones nuevas aparecen en **Ajustes** y se instalan con un clic.

## Privacidad

Tus datos se quedan en tu Mac. No hay cuentas ni estadísticas de uso, y las páginas solo responden a tu propio equipo. Si varias personas comparten el Mac con la sesión abierta a la vez, ten en cuenta que sus cuentas también pueden abrir esas páginas. MonitorX se conecta a internet para tres cosas:

| | Cuándo |
|---|---|
| Tu IP pública, desde `api.ipify.org` | mientras se ve la tarjeta de red |
| Versiones nuevas, desde GitHub | al abrir la app, y una vez al día |
| Los límites de tu plan, que consulta tu propio Claude Code | mientras los miras, o si la barra los muestra |

## Ligera

Medido en un M3 Pro: unos 24 MB de memoria y un 0,2 % de un núcleo en reposo, y alrededor de un 3 % de un núcleo con el panel abierto. El agente está escrito en Rust y la app en Swift.

## Compilarla

Necesitas Rust y Xcode.

```sh
./scripts/build-app.sh    # dist/MonitorX.app
cargo test
```

La API, las carpetas de datos y cómo se publican las versiones están en [docs/development.md](docs/development.md) (en inglés).

## Aportaciones

Toda aportación es bienvenida, grande o pequeña.

- **¿Has encontrado un fallo o tienes una idea?** [Abre un issue](https://github.com/aiuoki/MonitorX/issues/new). Si es un fallo, incluye tu versión de macOS, la de MonitorX (**Ajustes → Acerca de MonitorX**) y los pasos para verlo. Comprueba que las capturas no muestren tu IP pública.
- **¿Quieres cambiar el código?** Haz un fork del repositorio, crea una rama, ejecuta `cargo test` y abre un pull request que explique qué cambia y por qué. Si es algo grande, abre antes un issue para acordarlo.
- **Idiomas:** los issues y los pull requests van en inglés. Los textos de la app necesitan inglés y español; si solo hablas uno, dilo y añadiremos el otro.

Las aportaciones se publican con la misma [licencia MIT](LICENSE).

## Apoyar el proyecto

MonitorX es gratis. Si te resulta útil, puedes [invitarme a un café](https://buymeacoffee.com/danielceban). Una estrella también ayuda.

## Créditos

Hecha por [Daniel Ceban](https://github.com/aiuoki). Métricas del Mac gracias a [macmon](https://github.com/vladkens/macmon). Publicada con la [licencia MIT](LICENSE); licencias de las librerías que incluye: [THIRD-PARTY.txt](THIRD-PARTY.txt).

MonitorX es un proyecto independiente, sin relación con Anthropic ni Apple. Claude es una marca de Anthropic.
