# Despliegue de hardware y escalabilidad

Este documento define las condiciones recomendadas para desplegar el sistema en edificios de hasta 60 habitaciones. La instalación eléctrica debe ser diseñada, ejecutada y revisada por personal cualificado conforme a la normativa local.

## Topología RF

Ubicar el equipo `MASTER` en un punto elevado y razonablemente central respecto de los nodos. Mantenerlo alejado de gabinetes metálicos, tableros, bandejas, cámaras frigoríficas, mallas, ascensores y otras estructuras que puedan bloquear o reflejar la señal de 2,4 GHz. Validar la cobertura real, porque la distancia geométrica no sustituye una prueba de enlace entre habitaciones.

Los muros de block o concreto pueden producir atenuación considerable. Para pasillos o edificios largos, usar un ESP32-C3 con conector u.FL/IPEX y una antena externa de 3–5 dBi. Colocar la antena fuera de la caja o gabinete que concentra metal y orientarla verticalmente cuando los nodos estén distribuidos en una planta. La mejora de radiofrecuencia no elimina la necesidad de reforzar cobertura con relés o puntos intermedios donde el edificio impida una ruta estable.

Conectar el `MASTER` a la PC de recepción mediante un cable USB blindado de 1,5–2 m con núcleo de ferrita. Evitar cableado paralelo cercano a conductores de potencia, fuentes conmutadas y motores. Si la ubicación RF óptima no coincide con la de la PC, desplazar el enlace mediante una solución USB autorizada por el proveedor o usar el puente Ethernet descrito más adelante.

Para despliegues con más de 20 habitaciones, configurar un intervalo de reporte de 15–30 s. Cada `NODE` aplica jitter aleatorio de ±20% alrededor del intervalo para reducir sincronización de beacons y colisiones. Verificar capacidad, latencia y pérdida antes de ampliar el número de nodos.

## Actuadores y cargas LED

El SSR-40 DA es adecuado para conmutación de encendido y apagado, no para dimmer. Su red interna de protección o snubber puede presentar una corriente de fuga de aproximadamente 1–5 mA con la salida abierta. Esta fuga puede producir encendido débil, pulsos o parpadeo fantasma en focos LED.

Tras revisión por personal eléctrico competente, la carga puede incluir una resistencia de drenaje de `100 kΩ / 2 W` o un capacitor X2 de `0.1 µF / 275 V AC`, instalados en paralelo con la lámpara. Considerar disipación, tensión nominal, aislamiento, fusible apropiado y temperatura de operación del componente seleccionado.

El SSR-40 DA puede fallar en cortocircuito, dejando la carga energizada aunque la orden lógica sea OFF. La lógica de firmware y el estado informado no sustituyen un medio físico de seccionamiento ni una inspección periódica. Incluir desconexión de mantenimiento y usar detección externa de estado si la aplicación necesita identificar ese fallo.

Para cargas puras de iluminación inferiores a 2 A, se recomienda como alternativa un módulo de relevador electromecánico de 10 A con interfaz optoacoplada. Un relevador biestable reduce la energía mantenida cuando conviene, pero debe seleccionarse con posición segura, capacidad de aislamiento y control de polaridad adecuados. Verificar la capacidad de corte para cargas LED, sobretensión de entrada y vida útil de contactos.

## Seguridad eléctrica, control y mantenimiento

El firmware debe mantener `GPIO4` en `LOW` antes de ejecutar `pinMode(GPIO4, OUTPUT)`. La etapa de control usa un transistor NPN `2N2222` o `BC547` alimentado desde 5 V, con resistencia base de `1 kΩ` y pull-down de `10 kΩ` entre `GPIO4` y tierra. Confirmar la polaridad, el consumo de entrada del actuator y la ausencia de corriente inversa.

El circuito de potencia AC y el circuito DC deben conservar distancias de fuga y separación física suficientes. Para preservar el enlace RF, alojar la electrónica y el aislamiento AC/DC en una caja plástica no metálica, con barreras, prensaestopas, ventilación, fusible y grado de protección adecuados a la instalación. No usar la caja plástica como sustituto del aislamiento interno o de la puesta a tierra que corresponda al equipo.

### Ingeniería eléctrica de obra

Dimensionar el carril de 5 V con la suma de todas las cargas y margen de temperatura. Considerar un pico aproximado de 350 mA para el ESP32-C3 durante transmisión Wi-Fi, más la corriente de la bobina o entrada del SSR, la excitación de base de la etapa NPN, indicadores y cualquier periférico. Añadir holgura de diseño, sin ocultar picos transitorios; verificar caída de tensión, rizado y capacidad de la fuente en el peor caso. Proteger el 5 V contra inversión con un diodo Schottky dimensionado para corriente y caída de tensión, o con un P-MOSFET de polaridad inversa. Añadir una TVS compatible con la tensión máxima del riel y coordinarla con el dispositivo de limitación de corriente.

Seleccionar los fusibles AC desde la corriente continua de la carga, el tipo de arranque de la lámpara LED o del control resistivo, la tolerancia de red y un margen adecuado. El poder de corte nominal del fusible debe superar la corriente de cortocircuito prospectiva del punto de instalación; aplicar coordinación con el protector aguas arriba y la capacidad de corte del portafusible. En DC, usar fusible rápido o polyswitch dimensionado al cableado y a la corriente de falla, además de considerar la corriente de arranque y el rearme del dispositivo. No sustituir la protección AC por la protección DC ni mezclar sus criterios de actuación.

Determinar **creepage** y **clearance** entre AC, tierra y circuitos DC mediante IEC 60664-1, usando tensión nominal de 127/230 V AC, categoría de sobretensión, material del grupo de aislamiento, altitud y grado de contaminación 2. Revisar la geometría real de pistas, pads, soldadura, tornillos y cables; usar barreras o ranuras donde reduzcan validamente la distancia superficial. No fijar un valor único sin completar ese cálculo normativo y la evaluación de aprobación del conjunto.

Antes de intervenir bornes AC, aplicar LOTO (*Lockout/Tagout*): identificar y seccionar todas las fuentes; bloquear cada seccionador y etiquetarlo; comprobar un multímetro probado antes y después de medir; verificar ausencia de tensión en todos los conductores pertinentes respecto de tierra y entre fases/neutro; verificar descarga de capacitores, alimentaciones auxiliares y dispositivos de almacenamiento. Solo retirar el bloqueo cuando el trabajo, revisión y cierre del recinto hayan terminado, de acuerdo con el procedimiento local.

Reservar `GPIO5` para un override físico manual futuro, destinado a mantener control local cuando la PC de recepción esté apagada. El firmware actual no debe asignar esa función a otro periférico. El diseño futuro debe definir prioridad, estado seguro, enclavamiento y una indicación visible de override antes de conectarlo a la carga.

No energizar AC durante pruebas de banco USB-CDC. Comenzar con todos los terminales AC y conductores de red desconectados, verificar enumeración USB, carril de 5 V, estado seguro de `GPIO4`, LED indicador y comunicación NDJSON. Repetir la inspección de cableado después de cualquier mantenimiento. Solo personal cualificado debe energizar, medir o cerrar la caja final.

## Escalabilidad del transporte

La evolución prevista sustituye el enlace USB-CDC del `MASTER` por un puente TCP/Ethernet. El puente debe exponer el mismo flujo de líneas NDJSON, incluido el terminador de línea, las correlaciones `msg_id` y los eventos asíncronos. Así, la aplicación de recepción puede cambiar de transporte sin modificar el protocolo lógico ni los comandos remotos.

El nuevo transporte debe conservar aislamiento, reconexión, límites de longitud de línea, backpressure y una política clara ante desconexiones. Ubicar el módulo Ethernet junto al `MASTER` solo después de comprobar que su fuente, convertidor y cableado no degradan RF. Mantener USB-CDC disponible como transporte de provisión, diagnóstico y recuperación local.
