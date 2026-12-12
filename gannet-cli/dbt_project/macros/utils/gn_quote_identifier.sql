{# Changed by Gannet Observability. Apache-2.0, see NOTICE. #}
{%- macro gn_quote_identifier(identifier) -%}
    {%- if gannet.is_tsql() -%}
        [{{ identifier }}]
    {%- else -%}
        {{ identifier }}
    {%- endif -%}
{%- endmacro -%}
