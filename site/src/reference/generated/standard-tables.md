<!-- Generated from the code by `PATINA_BLESS=1 cargo test -p patina-cli docs`. Do not edit: change the code and generate it again. -->

## Fuel

| Id | Name | Values | Columns | Rows |
|---|---|---|---|---|
| `fuel.lambda_target` | Target lambda | `lambda` (λ) | `engine_speed` (rpm) | `manifold_pressure` (kPa), `air_mass` (mg/cyl), `engine_load` (%), `throttle_angle` (%) |

## Fuel / Airflow

| Id | Name | Values | Columns | Rows |
|---|---|---|---|---|
| `fuel.ve` | Volumetric efficiency | `percent` (%), `ve_mass` (g·K/kPa) | `engine_speed` (rpm) | `manifold_pressure` (kPa), `air_mass` (mg/cyl), `engine_load` (%), `throttle_angle` (%) |

## Fuel / Injectors

| Id | Name | Values | Columns | Rows |
|---|---|---|---|---|
| `fuel.injector.dead_time` | Injector dead time | `time` (ms) | `voltage` (V) | — (one-dimensional) |

## Spark

| Id | Name | Values | Columns | Rows |
|---|---|---|---|---|
| `spark.base` | Base spark advance | `spark_advance` (° BTDC) | `engine_speed` (rpm) | `manifold_pressure` (kPa), `air_mass` (mg/cyl), `engine_load` (%), `throttle_angle` (%) |

## Spark / Corrections

| Id | Name | Values | Columns | Rows |
|---|---|---|---|---|
| `spark.coolant_correction` | Spark correction by coolant temperature | `spark_advance` (° BTDC) | `temperature` (°C) | — (one-dimensional) |

## Spark / Knock

| Id | Name | Values | Columns | Rows |
|---|---|---|---|---|
| `spark.knock.retard_max` | Maximum knock retard | `spark_retard` (°) | `engine_speed` (rpm) | `manifold_pressure` (kPa), `air_mass` (mg/cyl), `engine_load` (%), `throttle_angle` (%) |

## Transmission / Shift

| Id | Name | Values | Columns | Rows |
|---|---|---|---|---|
| `trans.shift.down.2-1` | 2-1 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.down.3-2` | 3-2 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.down.4-3` | 4-3 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.down.5-4` | 5-4 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.down.6-5` | 6-5 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.down.7-6` | 7-6 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.down.8-7` | 8-7 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.down.9-8` | 9-8 downshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.1-2` | 1-2 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.2-3` | 2-3 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.3-4` | 3-4 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.4-5` | 4-5 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.5-6` | 5-6 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.6-7` | 6-7 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.7-8` | 7-8 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |
| `trans.shift.up.8-9` | 8-9 upshift point | `vehicle_speed` (km/h), `shaft_speed` (rpm), `engine_speed` (rpm) | `pedal_position` (%), `throttle_angle` (%) | — (one-dimensional) |

