{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}

{%- macro ref(model_name_or_package, model_name=none, v=none, version=none, package=none) -%}
  {%- set effective_version = v if v is not none else version -%}
  {%- if model_name is not none -%}
    {%- if effective_version is not none -%}
      {%- do return(builtins.ref(model_name_or_package, model_name, v=effective_version)) -%}
    {%- else -%}
      {%- do return(builtins.ref(model_name_or_package, model_name)) -%}
    {%- endif -%}
  {%- elif package is not none -%}
    {%- if effective_version is not none -%}
      {%- do return(builtins.ref(package, model_name_or_package, v=effective_version)) -%}
    {%- else -%}
      {%- do return(builtins.ref(package, model_name_or_package)) -%}
    {%- endif -%}
  {%- elif effective_version is not none -%}
    {%- do return(builtins.ref(model_name_or_package, v=effective_version)) -%}
  {%- else -%}
    {%- do return(builtins.ref(model_name_or_package)) -%}
  {%- endif -%}
{%- endmacro -%}
